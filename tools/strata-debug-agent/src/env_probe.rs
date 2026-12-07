//! Unified container `$PATH` builder and dynamic environment introspection (`containerEnv`).

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const SYSTEM_PATH_DIRS: [&str; 6] = [
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
];

const USER_REL_BIN_DIRS: [&str; 7] = [
    ".local/share/mise/shims",
    ".local/bin",
    ".cargo/bin",
    ".nix-profile/bin",
    ".pixi/bin",
    ".asdf/shims",
    ".bun/bin",
];

const EXTRA_TOOL_DIRS: [&str; 2] = ["/opt/strata/mise/shims", "/opt/strata/bin"];
const SYSTEM_MANAGERS: [&str; 5] = ["apt-get", "apk", "pacman", "dnf", "zypper"];
const USER_MANAGERS: [&str; 10] = [
    "mise", "uv", "pipx", "cargo", "npm", "pnpm", "bun", "nix", "brew", "pixi",
];

/// Collects candidate home directories (`$HOME`, `/home/*`, `/root`) in priority order.
pub(crate) fn collect_user_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            homes.push(p);
        }
    };
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        push(PathBuf::from(home));
    }
    if let Ok(rd) = fs::read_dir("/home") {
        let mut children: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        children.sort();
        for dir in children {
            push(dir);
        }
    }
    if Path::new("/root").is_dir() {
        push(PathBuf::from("/root"));
    }
    homes
}

fn collect_user_tool_dirs(homes: &[PathBuf], extra_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for home in homes {
        for rel in USER_REL_BIN_DIRS {
            let cand = home.join(rel);
            if cand.is_dir() {
                dirs.push(cand);
            }
        }
    }
    for extra in extra_dirs {
        if extra.is_dir() {
            dirs.push(extra.clone());
        }
    }
    dirs
}

/// Composes a deduplicated `PATH` string starting with system dirs, then `existing_path`,
/// then existing user-space tool dirs across `homes` and `extra_dirs`.
pub(crate) fn compose_container_path(
    existing_path: &str,
    homes: &[PathBuf],
    extra_dirs: &[PathBuf],
) -> String {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_str = |s: &str| {
        if !s.is_empty() && seen.insert(s.to_owned()) {
            out.push(s.to_owned());
        }
    };
    for sys in SYSTEM_PATH_DIRS {
        push_str(sys);
    }
    for entry in existing_path.split(':') {
        push_str(entry);
    }
    for dir in collect_user_tool_dirs(homes, extra_dirs) {
        push_str(&dir.to_string_lossy());
    }
    out.join(":")
}

/// Builds the unified system + user-space container `PATH`.
pub(crate) fn build_unified_container_path() -> String {
    let existing = std::env::var("PATH").unwrap_or_default();
    let homes = collect_user_homes();
    let extras: Vec<PathBuf> = EXTRA_TOOL_DIRS.iter().map(PathBuf::from).collect();
    compose_container_path(&existing, &homes, &extras)
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
}

/// Finds an executable `bin` inside `search_path`.
pub(crate) fn find_executable_in_path(bin: &str, search_path: &str) -> Option<PathBuf> {
    search_path
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(bin))
        .find(|cand| is_executable_file(cand))
}

/// Finds an executable `bin` across the unified container `PATH`.
pub(crate) fn find_in_container_path(bin: &str) -> Option<PathBuf> {
    find_executable_in_path(bin, &build_unified_container_path())
}

/// Parses `/etc/os-release` key-value lines into `{id, versionId, prettyName}`.
pub(crate) fn parse_os_release(raw: &str) -> Value {
    let mut id = None;
    let mut version_id = None;
    let mut pretty = None;
    for line in raw.lines() {
        let Some((k, v)) = line.trim().split_once('=') else {
            continue;
        };
        let val = v.trim().trim_matches('"').trim_matches('\'').to_owned();
        match k.trim() {
            "ID" => id = Some(val),
            "VERSION_ID" => version_id = Some(val),
            "PRETTY_NAME" => pretty = Some(val),
            _ => {}
        }
    }
    json!({
        "id": id,
        "versionId": version_id,
        "prettyName": pretty,
    })
}

/// Resolves the active container ID from `strata --json list` using hostname, default, or running state.
pub(crate) fn resolve_active_container_id(
    hostname: &str,
    containers: Option<&Value>,
) -> Option<String> {
    let arr = containers.and_then(Value::as_array)?;
    let host_trim = hostname.trim();
    if !host_trim.is_empty()
        && let Some(matched) = arr.iter().find(|c| {
            c.get("hostname").and_then(Value::as_str) == Some(host_trim)
                || c.get("id").and_then(Value::as_str) == Some(host_trim)
        })
        && let Some(id) = matched.get("id").and_then(Value::as_str)
    {
        return Some(id.to_owned());
    }
    arr.iter()
        .find(|c| {
            c.get("isDefault").and_then(Value::as_bool) == Some(true)
                && c.get("phase").and_then(Value::as_str) == Some("running")
        })
        .or_else(|| {
            arr.iter()
                .find(|c| c.get("phase").and_then(Value::as_str) == Some("running"))
        })
        .and_then(|c| c.get("id").and_then(Value::as_str))
        .map(str::to_owned)
}

/// Discovers available system and user-space package/tool managers on `search_path`.
pub(crate) fn discover_managers(search_path: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for name in SYSTEM_MANAGERS {
        if let Some(p) = find_executable_in_path(name, search_path) {
            out.push(json!({"name": name, "scope": "system", "path": p.to_string_lossy()}));
        }
    }
    for name in USER_MANAGERS {
        if let Some(p) = find_executable_in_path(name, search_path) {
            out.push(json!({"name": name, "scope": "user", "path": p.to_string_lossy()}));
        }
    }
    out
}

/// Summarizes installed tools from `strata tools list` or falls back to scanning `user_dirs`.
pub(crate) fn summarize_managed_tools(
    tools_list: Option<&Value>,
    user_dirs: &[PathBuf],
) -> Vec<Value> {
    if let Some(items) = tools_list
        .and_then(|v| v.get("items"))
        .and_then(Value::as_array)
    {
        let mut non_distro = Vec::new();
        let mut distro = Vec::new();
        for item in items {
            if item.get("group").and_then(Value::as_str) == Some("core-bridge") {
                continue;
            }
            let mgr = item.get("manager").and_then(Value::as_str).unwrap_or("");
            let mut obj = json!({
                "name": item.get("name").and_then(Value::as_str).unwrap_or(""),
                "manager": mgr,
                "version": item.get("version").and_then(Value::as_str).unwrap_or(""),
            });
            if let Some(path) = item.get("installPath").and_then(Value::as_str) {
                obj["path"] = json!(path);
            }
            if matches!(mgr, "apt" | "apk" | "pacman" | "dnf" | "system") {
                distro.push(obj);
            } else {
                non_distro.push(obj);
            }
        }
        non_distro.extend(distro);
        non_distro.truncate(60);
        return non_distro;
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for dir in user_dirs {
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if is_executable_file(&path)
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && seen.insert(name.to_owned())
            {
                out.push(
                    json!({"name": name, "manager": "discovered", "path": path.to_string_lossy()}),
                );
                if out.len() >= 40 {
                    return out;
                }
            }
        }
    }
    out
}

/// Collects dynamic container distro, user, managers, and tool inventory snapshot.
pub(crate) fn collect_container_env(
    containers: Option<&Value>,
    strata_tools_list: Option<&Value>,
) -> Value {
    let hostname = fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| std::env::var("HOSTNAME").unwrap_or_default());
    let distro =
        fs::read_to_string("/etc/os-release").map_or_else(|_| json!({}), |s| parse_os_release(&s));
    let homes = collect_user_homes();
    let extras: Vec<PathBuf> = EXTRA_TOOL_DIRS.iter().map(PathBuf::from).collect();
    let existing_path = std::env::var("PATH").unwrap_or_default();
    let search_path = compose_container_path(&existing_path, &homes, &extras);
    let user_dirs = collect_user_tool_dirs(&homes, &extras);

    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "root".to_owned());
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_owned());
    let home_strs: Vec<String> = homes
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();

    json!({
        "activeContainerId": resolve_active_container_id(&hostname, containers),
        "hostname": hostname,
        "distro": distro,
        "arch": std::env::consts::ARCH,
        "user": user,
        "home": home,
        "userHomes": home_strs,
        "managers": discover_managers(&search_path),
        "managedTools": summarize_managed_tools(strata_tools_list, &user_dirs),
    })
}

#[cfg(test)]
#[path = "env_probe/tests.rs"]
mod tests;
