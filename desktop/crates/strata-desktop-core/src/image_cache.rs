//! Platform-agnostic PC-side rootfs archive cache index, verification, and cleanup.

mod store;

use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub use store::{
    clear_cache_dir, compute_file_sha256, find_valid_cached_entry, list_cache_summary,
    write_cache_metadata_atomic,
};

pub(crate) const META_SUFFIX: &str = ".meta.json";
pub(crate) const TEMP_SUFFIX: &str = ".part";
const ARCHIVE_SUFFIXES: [&str; 6] = [".tar.zst", ".tar.xz", ".tar.gz", ".tar.bz2", ".tgz", ".tar"];

/// Errors emitted while validating, indexing, or pruning the PC-side rootfs image cache.
#[derive(Debug, Error)]
pub enum ImageCacheError {
    #[error("invalid download URL or SHA-256 digest: {0}")]
    InvalidSource(String),
    #[error("cached file path escapes cache directory")]
    InvalidFileName,
    #[error("image cache I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("image cache metadata JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Metadata sidecar persisted for each cached rootfs archive on disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CachedImageEntry {
    pub key: String,
    pub filename: String,
    pub file_name_on_disk: String,
    pub download_url: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub cached_at_ms: u64,
    #[serde(default)]
    pub distro_id: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub release: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
}

/// Aggregated cache state returned to the desktop UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImageCacheSummary {
    pub cache_dir: String,
    pub total_bytes: u64,
    pub entries: Vec<CachedImageEntry>,
}

/// Result returned after clearing the local image cache directory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClearImageCacheResult {
    pub removed_entries: usize,
    pub reclaimed_bytes: u64,
}

/// Current epoch timestamp in milliseconds (`0` only if system clock precedes Unix epoch).
#[must_use]
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Normalizes and validates an optional SHA-256 hex digest.
pub fn normalize_sha256(raw: Option<&str>) -> Result<Option<String>, ImageCacheError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let normalized = trimmed.to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ImageCacheError::InvalidSource(format!(
            "expected 64-character hex SHA-256, got length {}",
            normalized.len()
        )));
    }
    Ok(Some(normalized))
}

/// Derives a deterministic cache key (`sha256-<hex>` when SHA-256 is known, else `url-<sha256>`).
pub fn cache_key_for_source(
    expected_sha256: Option<&str>,
    download_url: &str,
) -> Result<String, ImageCacheError> {
    if let Some(sha) = normalize_sha256(expected_sha256)? {
        return Ok(format!("sha256-{sha}"));
    }
    let trimmed_url = download_url.trim();
    if trimmed_url.is_empty() {
        return Err(ImageCacheError::InvalidSource(
            "download URL cannot be empty when SHA-256 is omitted".to_owned(),
        ));
    }
    let digest = Sha256::digest(trimmed_url.as_bytes());
    Ok(format!("url-{}", hex::encode(digest)))
}

/// Picks a conservative archive suffix matching the filename hint or URL path.
#[must_use]
pub fn archive_suffix_from_hint(filename_hint: &str, download_url: &str) -> &'static str {
    let url_path = download_url
        .split(['?', '#'])
        .next()
        .unwrap_or(download_url);
    for candidate in [filename_hint.trim(), url_path] {
        let lower = candidate.to_ascii_lowercase();
        if let Some(ext) = ARCHIVE_SUFFIXES.iter().find(|s| lower.ends_with(*s)) {
            return ext;
        }
    }
    ".tar.gz"
}

/// Builds a safe, descriptive on-disk filename inside the cache directory.
#[must_use]
pub fn derive_cache_filename(key: &str, filename_hint: &str, download_url: &str) -> String {
    let ext = archive_suffix_from_hint(filename_hint, download_url);
    let stem_raw = filename_hint
        .trim()
        .strip_suffix(ext)
        .unwrap_or(filename_hint.trim());
    let clean_stem: String = stem_raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    let prefix = clean_stem.trim_matches(['.', '_']);
    let short_hash = key
        .split_once('-')
        .map(|(_, rest)| &rest[..rest.len().min(12)])
        .unwrap_or(&key[..key.len().min(12)]);
    if prefix.is_empty() {
        format!("{key}{ext}")
    } else {
        format!("{prefix}-{short_hash}{ext}")
    }
}

/// Returns the `.meta.json` sidecar path for a cache key.
#[must_use]
pub fn metadata_path(cache_dir: &Path, key: &str) -> PathBuf {
    cache_dir.join(format!("{key}{META_SUFFIX}"))
}

/// Returns the temporary `.part` path used for atomic downloads or metadata writes.
#[must_use]
pub fn part_path(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(TEMP_SUFFIX);
    PathBuf::from(os)
}

/// Resolves a stored single-component filename safely within `cache_dir`.
pub fn resolve_cache_file(cache_dir: &Path, file_name: &str) -> Result<PathBuf, ImageCacheError> {
    let mut components = Path::new(file_name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) if !file_name.is_empty() => {
            Ok(cache_dir.join(file_name))
        }
        _ => Err(ImageCacheError::InvalidFileName),
    }
}

#[cfg(test)]
mod tests;
