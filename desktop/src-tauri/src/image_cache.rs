//! Tauri commands and state for PC-side rootfs archive caching and streaming upload.

mod download;
mod upload;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use strata_desktop_core::image_cache::{
    CachedImageEntry, ClearImageCacheResult, ImageCacheSummary, clear_cache_dir,
    list_cache_summary, now_epoch_ms,
};
use tauri::{AppHandle, Emitter, Manager};

pub(crate) const IMAGE_CACHE_PROGRESS_EVENT: &str = "strata://image-cache-progress";
pub(crate) const PROGRESS_THROTTLE_MS: u128 = 120;

/// Active cancellation flags indexed by `pc_job_id`.
#[derive(Debug, Default)]
pub(crate) struct ImageCacheState {
    jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl ImageCacheState {
    fn register(&self, job_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.jobs.lock() {
            guard.insert(job_id.to_owned(), Arc::clone(&flag));
        }
        flag
    }

    fn cancel(&self, job_id: &str) -> bool {
        if let Ok(guard) = self.jobs.lock()
            && let Some(flag) = guard.get(job_id)
        {
            flag.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    fn finish(&self, job_id: &str) {
        if let Ok(mut guard) = self.jobs.lock() {
            guard.remove(job_id);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PcCacheProgressPayload {
    pub job_id: String,
    pub container: String,
    pub kind: String,
    pub state: String,
    pub stage: String,
    pub bytes_done: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstallFromCacheRequest {
    pub pc_job_id: String,
    pub base_url: String,
    pub token: String,
    pub container_id: String,
    pub filename: String,
    pub download_url: String,
    pub expected_sha256: Option<String>,
    pub expected_size_bytes: Option<u64>,
    pub distro_id: Option<String>,
    pub os: Option<String>,
    pub release: Option<String>,
    pub arch: Option<String>,
    pub size_mb: u64,
    pub hostname: Option<String>,
    pub enable_ssh: bool,
    pub ssh_port: Option<u16>,
    #[serde(default)]
    pub ssh_public_keys: Vec<String>,
    pub auto_start: bool,
    pub set_default: bool,
    pub host_bridge: bool,
    pub extra_char_devs: Option<Vec<String>>,
    pub kernel_diagnostic_mounts: bool,
    pub sync_android_dns: bool,
    pub noatime: bool,
    pub init_mode: Option<String>,
    pub default_user: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstallFromCacheResult {
    pub cache_hit: bool,
    pub entry: CachedImageEntry,
    pub job: serde_json::Value,
}

pub(crate) fn emit_progress(
    app: &AppHandle,
    pc_job_id: &str,
    container: &str,
    stage: &str,
    bytes_done: u64,
    bytes_total: Option<u64>,
    started_at_ms: u64,
) {
    let percent = bytes_total
        .filter(|&t| t > 0)
        .map(|t| ((bytes_done.min(t) as f64) / (t as f64)) * 100.0);
    let payload = PcCacheProgressPayload {
        job_id: pc_job_id.to_owned(),
        container: container.to_owned(),
        kind: "create".to_owned(),
        state: "running".to_owned(),
        stage: stage.to_owned(),
        bytes_done,
        bytes_total,
        percent,
        message: Some(stage.to_owned()),
        error: None,
        started_at_ms,
        updated_at_ms: now_epoch_ms(),
    };
    let _ = app.emit(IMAGE_CACHE_PROGRESS_EVENT, payload);
}

pub(crate) fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Relaxed) {
        Err("已取消镜像下载/上传任务".to_owned())
    } else {
        Ok(())
    }
}

fn resolve_image_cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_cache_dir()
        .map(|d| d.join("images"))
        .map_err(|e| format!("failed to resolve app cache directory: {e}"))
}

#[tauri::command]
pub(crate) async fn get_image_cache_summary(app: AppHandle) -> Result<ImageCacheSummary, String> {
    let dir = resolve_image_cache_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || list_cache_summary(&dir))
        .await
        .map_err(|e| format!("image cache summary task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn clear_image_cache(app: AppHandle) -> Result<ClearImageCacheResult, String> {
    let dir = resolve_image_cache_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || clear_cache_dir(&dir))
        .await
        .map_err(|e| format!("image cache cleanup task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) fn open_image_cache_dir(app: AppHandle) -> Result<String, String> {
    let dir = resolve_image_cache_dir(&app)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create image cache directory: {e}"))?;
    let target = dir.to_string_lossy().into_owned();
    let status = if cfg!(target_os = "windows") {
        Command::new("explorer.exe").arg(&dir).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(&dir).spawn()
    } else {
        Command::new("xdg-open").arg(&dir).spawn()
    };
    status.map_err(|e| format!("failed to open image cache folder: {e}"))?;
    Ok(target)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) fn cancel_image_cache_job(
    state: tauri::State<'_, ImageCacheState>,
    pc_job_id: String,
) -> bool {
    state.cancel(&pc_job_id)
}

#[tauri::command]
pub(crate) async fn install_from_image_cache(
    app: AppHandle,
    state: tauri::State<'_, ImageCacheState>,
    req: InstallFromCacheRequest,
) -> Result<InstallFromCacheResult, String> {
    let cache_dir = resolve_image_cache_dir(&app)?;
    let started_at_ms = now_epoch_ms();
    let cancelled = state.register(&req.pc_job_id);
    let outcome = async {
        let (entry, archive_path, cache_hit) = download::ensure_cached_file(
            &app,
            &cache_dir,
            &req,
            started_at_ms,
            Arc::clone(&cancelled),
        )
        .await?;
        let job =
            upload::upload_cached_file(&app, &archive_path, &entry, &req, started_at_ms, cancelled)
                .await?;
        Ok(InstallFromCacheResult {
            cache_hit,
            entry,
            job,
        })
    }
    .await;
    state.finish(&req.pc_job_id);
    outcome
}
