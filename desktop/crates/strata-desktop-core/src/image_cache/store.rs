use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::{
    CachedImageEntry, ClearImageCacheResult, ImageCacheError, ImageCacheSummary, META_SUFFIX,
    TEMP_SUFFIX, metadata_path, normalize_sha256, part_path, resolve_cache_file,
};

const SHA_CHUNK_BYTES: usize = 256 * 1024;

fn has_suffix(path: &Path, suffix: &str) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.ends_with(suffix))
}

fn read_entry_and_verify_path(
    cache_dir: &Path,
    meta_path: &Path,
) -> Option<(CachedImageEntry, PathBuf, u64)> {
    let raw = fs::read(meta_path).ok()?;
    let entry: CachedImageEntry = serde_json::from_slice(&raw).ok()?;
    let archive_path = resolve_cache_file(cache_dir, &entry.file_name_on_disk).ok()?;
    let meta = fs::symlink_metadata(&archive_path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 {
        return None;
    }
    Some((entry, archive_path, meta.len()))
}

/// Computes `(lowercase_hex_sha256, byte_len)` for a regular file.
pub fn compute_file_sha256(path: &Path) -> Result<(String, u64), ImageCacheError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; SHA_CHUNK_BYTES];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// Writes `entry` atomically to `<cache_dir>/<key>.meta.json`.
pub fn write_cache_metadata_atomic(
    cache_dir: &Path,
    entry: &CachedImageEntry,
) -> Result<(), ImageCacheError> {
    fs::create_dir_all(cache_dir)?;
    let meta = metadata_path(cache_dir, &entry.key);
    let tmp = part_path(&meta);
    let bytes = serde_json::to_vec_pretty(entry)?;
    {
        let mut f = File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    fs::rename(tmp, meta)?;
    Ok(())
}

/// Verifies whether `key` exists in `cache_dir` with intact size and matching SHA-256.
pub fn find_valid_cached_entry(
    cache_dir: &Path,
    key: &str,
    expected_sha256: Option<&str>,
) -> Result<Option<(CachedImageEntry, PathBuf)>, ImageCacheError> {
    let meta_file = metadata_path(cache_dir, key);
    if !meta_file.is_file() {
        return Ok(None);
    }
    let Some((entry, archive_path, file_len)) = read_entry_and_verify_path(cache_dir, &meta_file)
    else {
        return Ok(None);
    };
    if entry.size_bytes > 0 && file_len != entry.size_bytes {
        return Ok(None);
    }
    let expected = normalize_sha256(expected_sha256)?;
    let (actual_sha, actual_len) = compute_file_sha256(&archive_path)?;
    if actual_len != file_len || (!entry.sha256.is_empty() && actual_sha != entry.sha256) {
        return Ok(None);
    }
    if let Some(exp) = expected
        && actual_sha != exp
    {
        return Ok(None);
    }
    Ok(Some((entry, archive_path)))
}

/// Lists valid cached archives sorted newest-first without scanning whole file contents.
pub fn list_cache_summary(cache_dir: &Path) -> Result<ImageCacheSummary, ImageCacheError> {
    let dir_str = cache_dir.to_string_lossy().into_owned();
    if !cache_dir.exists() {
        return Ok(ImageCacheSummary {
            cache_dir: dir_str,
            total_bytes: 0,
            entries: Vec::new(),
        });
    }
    let mut entries = Vec::new();
    let mut total_bytes = 0u64;
    for item in fs::read_dir(cache_dir)? {
        let Ok(item) = item else { continue };
        let path = item.path();
        if !has_suffix(&path, META_SUFFIX) {
            continue;
        }
        let Some((entry, _archive_path, file_len)) = read_entry_and_verify_path(cache_dir, &path)
        else {
            continue;
        };
        total_bytes = total_bytes.saturating_add(file_len);
        entries.push(entry);
    }
    entries.sort_by_key(|a| std::cmp::Reverse(a.cached_at_ms));
    Ok(ImageCacheSummary {
        cache_dir: dir_str,
        total_bytes,
        entries,
    })
}

/// Removes all cached archives, sidecar metadata, and stale `.part` files from `cache_dir`.
pub fn clear_cache_dir(cache_dir: &Path) -> Result<ClearImageCacheResult, ImageCacheError> {
    if !cache_dir.exists() {
        return Ok(ClearImageCacheResult {
            removed_entries: 0,
            reclaimed_bytes: 0,
        });
    }
    let mut removed_entries = 0usize;
    let mut reclaimed_bytes = 0u64;
    for item in fs::read_dir(cache_dir)? {
        let Ok(item) = item else { continue };
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let len = meta.len();
        if fs::remove_file(&path).is_ok() {
            reclaimed_bytes = reclaimed_bytes.saturating_add(len);
            if !has_suffix(&path, META_SUFFIX) && !has_suffix(&path, TEMP_SUFFIX) {
                removed_entries += 1;
            }
        }
    }
    Ok(ClearImageCacheResult {
        removed_entries,
        reclaimed_bytes,
    })
}
