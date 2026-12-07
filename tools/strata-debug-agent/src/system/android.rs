//! Android host diagnostics: input devices (`getevent -lp`), read-only `/sys`/`/proc` nodes, and SQLite snapshots.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::{Value, json};

use super::parsers::{parse_getevent_devices, validate_readonly_sql, validate_sysfs_path};
use crate::host::run_host;

/// Enumerates input device descriptors and touch/key capabilities via `getevent -lp`.
pub(crate) async fn inspect_inputs() -> Value {
    let res = run_host(
        &["/system/bin/getevent", "-lp"],
        None,
        Duration::from_secs(10),
    )
    .await;
    if !res.ok() && res.stdout.is_empty() {
        return json!({"ok": false, "error": res.stderr_text()});
    }
    let devs = parse_getevent_devices(&res.stdout_text());
    json!({"ok": true, "count": devs.len(), "devices": devs})
}

/// Reads a bounded file or lists a directory strictly under `/sys/` or `/proc/`.
pub(crate) async fn inspect_sysfs(raw_path: &str) -> Value {
    let norm = match validate_sysfs_path(raw_path) {
        Ok(n) => n,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let res = run_host(
        &[
            "/system/bin/sh",
            "-c",
            r#"if test -d "$1"; then echo "__DIR__"; /system/bin/ls -1 "$1"; elif test -e "$1"; then echo "__FILE__"; /system/bin/head -c 16384 "$1"; else echo "__MISSING__"; fi"#,
            "_",
            &norm,
        ],
        None,
        Duration::from_secs(5),
    )
    .await;
    let text = res.stdout_text();
    if let Some(rest) = text.strip_prefix("__DIR__\n") {
        let entries: Vec<&str> = rest.lines().filter(|l| !l.is_empty()).collect();
        json!({"ok": true, "path": norm, "type": "dir", "entries": entries})
    } else if let Some(rest) = text.strip_prefix("__FILE__\n") {
        json!({"ok": true, "path": norm, "type": "file", "content": rest, "bytes": rest.len()})
    } else {
        json!({"ok": false, "path": norm, "error": "node not found"})
    }
}

/// Copies a host or local SQLite DB (+ WAL/SHM) to a temp dir and executes a bounded read-only query.
pub(crate) async fn sqlite_inspect(
    db_path: &str,
    mode: &str,
    sql: Option<&str>,
    limit: usize,
) -> Value {
    let query = if mode == "tables" {
        "SELECT name, type FROM sqlite_master WHERE type IN ('table', 'view') ORDER BY name"
            .to_owned()
    } else {
        let Some(raw_sql) = sql else {
            return json!({"ok": false, "error": "sql is required when mode is 'query'"});
        };
        match validate_readonly_sql(raw_sql) {
            Ok(q) => q,
            Err(e) => return json!({"ok": false, "error": e}),
        }
    };

    let (tmp_dir, dst) = match create_sqlite_snapshot(db_path).await {
        Ok(pair) => pair,
        Err(err) => return json!({"ok": false, "dbPath": db_path, "error": err}),
    };
    let rows_res = query_snapshot_json(&dst, &query, limit).await;
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let (rows, truncated) = match rows_res {
        Ok(pair) => pair,
        Err(err) => return json!({"ok": false, "dbPath": db_path, "error": err}),
    };
    if mode == "tables" {
        json!({"ok": true, "dbPath": db_path, "tables": rows})
    } else {
        json!({"ok": true, "dbPath": db_path, "count": rows.len(), "truncated": truncated, "rows": rows})
    }
}

/// Creates a temporary directory containing a consistent `.db` (+ `-wal`/`-shm`) snapshot.
pub(super) async fn create_sqlite_snapshot(src: &str) -> Result<(PathBuf, PathBuf), String> {
    let tmp_dir =
        std::env::temp_dir().join(format!("strata-db-{}-{}", std::process::id(), now_nanos()));
    std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("create tmpdir failed: {e}"))?;
    let dst = tmp_dir.join("snapshot.db");
    if let Err(err) = snapshot_sqlite(src, &dst).await {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(err);
    }
    Ok((tmp_dir, dst))
}

fn value_ref_to_json(val: ValueRef<'_>) -> Value {
    match val {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Value::String(format!("base64:{}", STANDARD.encode(b))),
    }
}

fn query_snapshot_sync(
    dst: &Path,
    query: &str,
    limit: usize,
) -> Result<(Vec<Value>, bool), String> {
    let mut conn = Connection::open_with_flags(
        dst,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("open sqlite snapshot failed: {e}"))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("set busy_timeout failed: {e}"))?;
    conn.execute_batch("PRAGMA query_only = ON;")
        .map_err(|e| format!("enable query_only failed: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(10);
    conn.progress_handler(10_000, Some(move || Instant::now() >= deadline))
        .map_err(|e| format!("install progress handler failed: {e}"))?;

    let mut stmt = conn
        .prepare(query)
        .map_err(|e| format!("sqlite query failed: {e}"))?;
    if !stmt.readonly() {
        return Err("only read-only SQLite statements are allowed".to_owned());
    }
    let col_count = stmt.column_count();
    let col_names: Vec<String> = (0..col_count)
        .map(|idx| stmt.column_name(idx).unwrap_or("").to_owned())
        .collect();

    let mut out = Vec::new();
    let mut truncated = false;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("sqlite query execution failed: {e}"))?;
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("sqlite row fetch failed: {e}"))?
    {
        if col_count == 0 {
            continue;
        }
        if limit > 0 && out.len() >= limit {
            truncated = true;
            break;
        }
        let mut map = serde_json::Map::with_capacity(col_count);
        for (idx, name) in col_names.iter().enumerate() {
            let cell = row
                .get_ref(idx)
                .map_err(|e| format!("sqlite column read failed: {e}"))?;
            map.insert(name.clone(), value_ref_to_json(cell));
        }
        out.push(Value::Object(map));
    }
    Ok((out, truncated))
}

/// Executes a bounded read-only SQLite query against a local snapshot file via embedded `rusqlite`.
pub(super) async fn query_snapshot_json(
    dst: &Path,
    query: &str,
    limit: usize,
) -> Result<(Vec<Value>, bool), String> {
    let dst_owned = dst.to_path_buf();
    let query_owned = query.to_owned();
    tokio::task::spawn_blocking(move || query_snapshot_sync(&dst_owned, &query_owned, limit))
        .await
        .map_err(|e| format!("sqlite task join failed: {e}"))?
}

async fn snapshot_sqlite(src: &str, dst: &Path) -> Result<(), String> {
    for suffix in ["", "-wal", "-shm"] {
        let s = format!("{src}{suffix}");
        let d_owned = format!("{}{suffix}", dst.to_string_lossy());
        let d = Path::new(&d_owned);
        if Path::new(&s).is_file() {
            std::fs::copy(&s, d).map_err(|e| format!("copy {s} failed: {e}"))?;
        } else {
            let res = run_host(&["/system/bin/cat", &s], None, Duration::from_secs(15)).await;
            if res.ok() {
                std::fs::write(d, &res.stdout)
                    .map_err(|e| format!("write snapshot failed: {e}"))?;
            } else if suffix.is_empty() {
                return Err(format!("database not found or unreadable: {src}"));
            }
        }
    }
    Ok(())
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDbCleanup(PathBuf);

    impl Drop for TempDbCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup_wal_fixture_db(dir: &Path) -> Result<(PathBuf, Connection), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let db = dir.join("fixture.db");
        let conn = Connection::open(&db).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE settings (id INTEGER PRIMARY KEY, k TEXT NOT NULL, v BLOB);
             INSERT INTO settings VALUES (1, 'a', X'DEADBEEF'), (2, 'b', NULL);
             CREATE TABLE kv (k TEXT PRIMARY KEY, val INTEGER) WITHOUT ROWID;
             INSERT INTO kv VALUES ('x', 42);
             CREATE TABLE s_cfg (id INTEGER PRIMARY KEY, f REAL, g INTEGER GENERATED ALWAYS AS (id + 1) VIRTUAL) STRICT;
             INSERT INTO s_cfg (id, f) VALUES (3, 1.5);
             CREATE VIRTUAL TABLE logs_fts USING fts5(tag, msg);
             INSERT INTO logs_fts VALUES ('SF', 'vsync missed');
             PRAGMA wal_checkpoint(TRUNCATE);
             CREATE TABLE wal_only (id INTEGER PRIMARY KEY, tag TEXT NOT NULL);
             INSERT INTO wal_only VALUES (1, 'uncheckpointed');",
        )
        .map_err(|e| e.to_string())?;
        Ok((db, conn))
    }

    #[tokio::test]
    async fn queries_wal_snapshot_types_cte_fts5_and_truncates() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("strata-sqtest-{}", now_nanos()));
        let _cleanup = TempDbCleanup(dir.clone());
        let (db, _writer) = setup_wal_fixture_db(&dir)?;
        let db_str = db.to_string_lossy().into_owned();

        let tables = sqlite_inspect(&db_str, "tables", None, 0).await;
        assert_eq!(tables["ok"], json!(true));
        let tlist = tables["tables"].as_array().ok_or("missing tables array")?;
        assert!(tlist.iter().any(|r| r["name"] == "wal_only"));

        let fts = sqlite_inspect(
            &db_str,
            "query",
            Some("SELECT tag, json_extract('{\"n\":7}', '$.n') AS n FROM logs_fts WHERE logs_fts MATCH 'vsync'"),
            10,
        )
        .await;
        assert_eq!(fts["rows"][0]["tag"], json!("SF"));
        assert_eq!(fts["rows"][0]["n"], json!(7));

        let lim = sqlite_inspect(
            &db_str,
            "query",
            Some("WITH w AS (SELECT id FROM settings) SELECT s.id, s.v FROM settings s JOIN w ON s.id = w.id ORDER BY s.id"),
            1,
        )
        .await;
        assert_eq!(lim["count"], json!(1));
        assert_eq!(lim["truncated"], json!(true));
        assert_eq!(lim["rows"][0]["v"], json!("base64:3q2+7w=="));
        Ok(())
    }

    #[tokio::test]
    async fn rejects_write_queries_at_validator_and_engine_layers() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("strata-sqro-{}", now_nanos()));
        let _cleanup = TempDbCleanup(dir.clone());
        let (db, _writer) = setup_wal_fixture_db(&dir)?;
        let db_str = db.to_string_lossy().into_owned();

        let blocked = sqlite_inspect(&db_str, "query", Some("DELETE FROM settings"), 10).await;
        assert_eq!(blocked["ok"], json!(false));

        assert!(query_snapshot_sync(&db, "DELETE FROM settings", 10).is_err());
        assert!(query_snapshot_sync(&db, "PRAGMA user_version = 1", 10).is_err());
        Ok(())
    }
}
