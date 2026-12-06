use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use futures_util::StreamExt;
use reqwest::Client;
use sha2::{Digest, Sha256};
use strata_desktop_core::image_cache::{
    CachedImageEntry, archive_suffix_from_hint, cache_key_for_source, compute_file_sha256,
    derive_cache_filename, find_valid_cached_entry, normalize_sha256, now_epoch_ms, part_path,
    write_cache_metadata_atomic,
};
use tauri::AppHandle;
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt;

use super::{InstallFromCacheRequest, PROGRESS_THROTTLE_MS, check_cancelled, emit_progress};

pub(crate) async fn ensure_cached_file(
    app: &AppHandle,
    cache_dir: &Path,
    req: &InstallFromCacheRequest,
    started_at_ms: u64,
    cancelled: Arc<AtomicBool>,
) -> Result<(CachedImageEntry, PathBuf, bool), String> {
    let key = cache_key_for_source(req.expected_sha256.as_deref(), &req.download_url)
        .map_err(|e| e.to_string())?;
    let expected = req.expected_sha256.clone();
    let dir_owned = cache_dir.to_path_buf();
    let key_owned = key.clone();
    if let Some((entry, path)) = tokio::task::spawn_blocking(move || {
        find_valid_cached_entry(&dir_owned, &key_owned, expected.as_deref())
    })
    .await
    .map_err(|e| format!("cache verification task failed: {e}"))?
    .map_err(|e| e.to_string())?
    {
        emit_progress(
            app,
            &req.pc_job_id,
            &req.container_id,
            "命中本机镜像缓存，准备推送到设备…",
            entry.size_bytes,
            Some(entry.size_bytes),
            started_at_ms,
        );
        return Ok((entry, path, true));
    }

    check_cancelled(&cancelled)?;
    fs::create_dir_all(cache_dir)
        .await
        .map_err(|e| format!("failed to create cache dir: {e}"))?;
    let file_name = derive_cache_filename(&key, &req.filename, &req.download_url);
    let final_path = cache_dir.join(&file_name);
    let temp_path = part_path(&final_path);

    let (actual_sha, done_bytes) =
        download_stream_to_temp(app, &temp_path, req, started_at_ms, &cancelled).await?;

    emit_progress(
        app,
        &req.pc_job_id,
        &req.container_id,
        "正在校验镜像 SHA-256…",
        done_bytes,
        Some(done_bytes),
        started_at_ms,
    );
    if let Some(expected_sha) =
        normalize_sha256(req.expected_sha256.as_deref()).map_err(|e| e.to_string())?
        && actual_sha != expected_sha
    {
        let _ = fs::remove_file(&temp_path).await;
        return Err(format!(
            "下载校验失败: SHA-256 不匹配 (期望 {expected_sha}, 实际 {actual_sha})"
        ));
    }

    let final_sha = if actual_sha.is_empty() {
        let p = temp_path.clone();
        tokio::task::spawn_blocking(move || compute_file_sha256(&p))
            .await
            .map_err(|e| format!("SHA task failed: {e}"))?
            .map_err(|e| e.to_string())?
            .0
    } else {
        actual_sha
    };

    fs::rename(&temp_path, &final_path)
        .await
        .map_err(|e| format!("提交缓存文件失败: {e}"))?;

    let display_name = if req.filename.trim().is_empty() {
        format!(
            "{}{}",
            req.distro_id.as_deref().unwrap_or("rootfs"),
            archive_suffix_from_hint(&req.filename, &req.download_url)
        )
    } else {
        req.filename.trim().to_owned()
    };
    let entry = CachedImageEntry {
        key,
        filename: display_name,
        file_name_on_disk: file_name,
        download_url: req.download_url.trim().to_owned(),
        sha256: final_sha,
        size_bytes: done_bytes,
        cached_at_ms: now_epoch_ms(),
        distro_id: req.distro_id.clone(),
        os: req.os.clone(),
        release: req.release.clone(),
        arch: req.arch.clone(),
    };
    let dir_meta = cache_dir.to_path_buf();
    let entry_meta = entry.clone();
    tokio::task::spawn_blocking(move || write_cache_metadata_atomic(&dir_meta, &entry_meta))
        .await
        .map_err(|e| format!("write metadata task failed: {e}"))?
        .map_err(|e| e.to_string())?;
    Ok((entry, final_path, false))
}

async fn download_stream_to_temp(
    app: &AppHandle,
    temp_path: &Path,
    req: &InstallFromCacheRequest,
    started_at_ms: u64,
    cancelled: &AtomicBool,
) -> Result<(String, u64), String> {
    let cdn_client = Client::builder()
        .user_agent("StrataDesktop/0.3")
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;
    let resp = cdn_client
        .get(req.download_url.trim())
        .send()
        .await
        .map_err(|e| format!("下载镜像失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载镜像失败: HTTP {}", resp.status()));
    }

    let total_bytes = resp.content_length().or(req.expected_size_bytes);
    let mut file = File::create(temp_path)
        .await
        .map_err(|e| format!("创建缓存临时文件失败: {e}"))?;
    let mut stream = resp.bytes_stream();
    let mut hasher = Sha256::new();
    let mut done_bytes = 0u64;
    let mut last_emit = Instant::now();
    emit_progress(
        app,
        &req.pc_job_id,
        &req.container_id,
        "正在从镜像源下载到本机缓存…",
        0,
        total_bytes,
        started_at_ms,
    );

    while let Some(chunk_res) = stream.next().await {
        if let Err(err) = check_cancelled(cancelled) {
            drop(file);
            let _ = fs::remove_file(temp_path).await;
            return Err(err);
        }
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(temp_path).await;
                return Err(format!("下载数据流中断: {e}"));
            }
        };
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = fs::remove_file(temp_path).await;
            return Err(format!("写入缓存文件失败: {e}"));
        }
        hasher.update(&chunk);
        done_bytes = done_bytes.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if last_emit.elapsed().as_millis() >= PROGRESS_THROTTLE_MS {
            last_emit = Instant::now();
            emit_progress(
                app,
                &req.pc_job_id,
                &req.container_id,
                "正在从镜像源下载到本机缓存…",
                done_bytes,
                total_bytes,
                started_at_ms,
            );
        }
    }
    file.flush()
        .await
        .map_err(|e| format!("刷新缓存文件失败: {e}"))?;
    file.sync_all()
        .await
        .map_err(|e| format!("落盘缓存文件失败: {e}"))?;
    Ok((hex::encode(hasher.finalize()), done_bytes))
}
