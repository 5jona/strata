use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Instant;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{Body, Client};
use strata_desktop_core::image_cache::CachedImageEntry;
use tauri::AppHandle;
use tokio::fs::File;
use tokio_util::io::ReaderStream;

use super::{InstallFromCacheRequest, PROGRESS_THROTTLE_MS, check_cancelled, emit_progress};

fn enc(v: &str) -> String {
    utf8_percent_encode(v, NON_ALPHANUMERIC).to_string()
}

struct ProgressUploadStream {
    inner: ReaderStream<File>,
    app: AppHandle,
    pc_job_id: String,
    container_id: String,
    total_bytes: u64,
    sent_bytes: u64,
    started_at_ms: u64,
    last_emit: Instant,
    cancelled: Arc<AtomicBool>,
}

impl futures_util::Stream for ProgressUploadStream {
    type Item = <ReaderStream<File> as futures_util::Stream>::Item;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Poll::Ready(Some(Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "已取消上传",
            ))));
        }
        match Pin::new(&mut self.inner).poll_next(cx) {
            Poll::Ready(Some(Ok(bytes))) => {
                let n = u64::try_from(bytes.len()).unwrap_or(0);
                self.sent_bytes = self.sent_bytes.saturating_add(n);
                if self.last_emit.elapsed().as_millis() >= PROGRESS_THROTTLE_MS
                    || self.sent_bytes >= self.total_bytes
                {
                    self.last_emit = Instant::now();
                    emit_progress(
                        &self.app,
                        &self.pc_job_id,
                        &self.container_id,
                        "正在从本机缓存推送到手机…",
                        self.sent_bytes,
                        Some(self.total_bytes),
                        self.started_at_ms,
                    );
                }
                Poll::Ready(Some(Ok(bytes)))
            }
            other => other,
        }
    }
}

pub(crate) fn build_import_url(req: &InstallFromCacheRequest, entry: &CachedImageEntry) -> String {
    let mut pairs = vec![
        ("id", req.container_id.trim().to_owned()),
        ("filename", entry.file_name_on_disk.clone()),
        ("sizeMb", req.size_mb.to_string()),
        ("enableSsh", req.enable_ssh.to_string()),
        ("autoStart", req.auto_start.to_string()),
        ("setDefault", req.set_default.to_string()),
        ("hostBridge", req.host_bridge.to_string()),
        (
            "kernelDiagnosticMounts",
            req.kernel_diagnostic_mounts.to_string(),
        ),
        ("syncAndroidDns", req.sync_android_dns.to_string()),
        ("noatime", req.noatime.to_string()),
    ];
    if let Some(h) = req
        .hostname
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        pairs.push(("hostname", h.to_owned()));
    }
    if req.enable_ssh
        && let Some(port) = req.ssh_port
    {
        pairs.push(("sshPort", port.to_string()));
    }
    if let Some(mode) = req.init_mode.as_deref().filter(|s| !s.is_empty()) {
        pairs.push(("initMode", mode.to_owned()));
    }
    if let Some(user) = req
        .default_user
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        pairs.push(("defaultUser", user.to_owned()));
    }
    let sha = req
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&entry.sha256);
    if !sha.is_empty() {
        pairs.push(("expectedSha256", sha.to_owned()));
    }
    if let Some(devs) = &req.extra_char_devs {
        let val = if devs.is_empty() {
            "none".to_owned()
        } else {
            devs.join(",")
        };
        pairs.push(("extraCharDevs", val));
    }
    let keys: Vec<String> = req
        .ssh_public_keys
        .iter()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .collect();
    if req.enable_ssh
        && !keys.is_empty()
        && let Ok(json) = serde_json::to_string(&keys)
    {
        pairs.push(("sshPublicKeys", json));
    }
    let qs = pairs
        .into_iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(&v)))
        .collect::<Vec<_>>()
        .join("&");
    format!(
        "{}/api/images/import?{qs}",
        req.base_url.trim_end_matches('/')
    )
}

pub(crate) async fn upload_cached_file(
    app: &AppHandle,
    archive_path: &Path,
    entry: &CachedImageEntry,
    req: &InstallFromCacheRequest,
    started_at_ms: u64,
    cancelled: Arc<AtomicBool>,
) -> Result<serde_json::Value, String> {
    check_cancelled(&cancelled)?;
    let file = File::open(archive_path)
        .await
        .map_err(|e| format!("打开本地缓存镜像失败: {e}"))?;
    let meta = file
        .metadata()
        .await
        .map_err(|e| format!("读取缓存文件大小失败: {e}"))?;
    let total_bytes = meta.len();
    emit_progress(
        app,
        &req.pc_job_id,
        &req.container_id,
        "正在从本机缓存推送到手机…",
        0,
        Some(total_bytes),
        started_at_ms,
    );
    let stream = ProgressUploadStream {
        inner: ReaderStream::with_capacity(file, 256 * 1024),
        app: app.clone(),
        pc_job_id: req.pc_job_id.clone(),
        container_id: req.container_id.clone(),
        total_bytes,
        sent_bytes: 0,
        started_at_ms,
        last_emit: Instant::now(),
        cancelled,
    };
    let device_client = Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| format!("failed to build device upload HTTP client: {e}"))?;
    let url = build_import_url(req, entry);
    let mut builder = device_client
        .post(url)
        .header("Content-Type", "application/octet-stream")
        .header("Content-Length", total_bytes.to_string())
        .body(Body::wrap_stream(stream));
    if !req.token.trim().is_empty() {
        builder = builder.header("Authorization", format!("Bearer {}", req.token.trim()));
    }
    let resp = builder
        .send()
        .await
        .map_err(|e| format!("推送缓存镜像到设备失败: {e}"))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("读取设备上传响应失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("设备导入失败 (HTTP {}): {text}", status.as_u16()));
    }
    serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|e| format!("解析设备导入任务响应失败: {e}"))
}
