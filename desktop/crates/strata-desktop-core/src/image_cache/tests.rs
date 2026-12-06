use std::fs;

use super::*;

fn temp_cache_dir(tag: &str) -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "strata-image-cache-test-{}-{tag}-{}",
        std::process::id(),
        now_epoch_ms()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn cache_key_uses_normalized_sha256_when_available_and_falls_back_to_url_hash()
-> Result<(), ImageCacheError> {
    let sha = "A".repeat(64);
    let key_sha = cache_key_for_source(Some(&sha), "https://example.invalid/a.tar.xz")?;
    assert_eq!(key_sha, format!("sha256-{}", "a".repeat(64)));

    let key_url = cache_key_for_source(None, "https://example.invalid/rootfs.tar.zst")?;
    assert!(key_url.starts_with("url-"));
    assert_eq!(key_url.len(), 68);

    assert!(cache_key_for_source(Some("bad-sha"), "https://example.invalid/a.tar.xz").is_err());
    assert!(cache_key_for_source(None, "   ").is_err());
    Ok(())
}

#[test]
fn derive_filename_preserves_multi_dot_extension_and_sanitizes() {
    let key = format!("sha256-{}", "deadbeef".repeat(8));
    let name = derive_cache_filename(
        &key,
        "ubuntu noble arm64.tar.xz",
        "https://cdn.example/rootfs.tar.xz",
    );
    assert!(name.starts_with("ubuntu_noble_arm64-deadbeefdead"));
    assert!(name.ends_with(".tar.xz"));
}

#[test]
fn find_valid_entry_verifies_sha256_lists_and_clears() -> Result<(), ImageCacheError> {
    let dir = temp_cache_dir("verify")?;
    let payload = b"synthetic rootfs archive bytes for cache test";
    let expected_sha = hex::encode(Sha256::digest(payload));
    let key = cache_key_for_source(Some(&expected_sha), "https://example.invalid/r.tar.gz")?;
    let file_name = derive_cache_filename(
        &key,
        "debian-trixie.tar.gz",
        "https://example.invalid/r.tar.gz",
    );
    let archive_path = dir.join(&file_name);
    fs::write(&archive_path, payload)?;

    let entry = CachedImageEntry {
        key: key.clone(),
        filename: "debian-trixie.tar.gz".to_owned(),
        file_name_on_disk: file_name,
        download_url: "https://example.invalid/r.tar.gz".to_owned(),
        sha256: expected_sha.clone(),
        size_bytes: u64::try_from(payload.len()).unwrap_or(0),
        cached_at_ms: 1_700_000_000_000,
        distro_id: Some("debian-trixie-arm64".to_owned()),
        os: Some("Debian".to_owned()),
        release: Some("trixie".to_owned()),
        arch: Some("arm64".to_owned()),
    };
    write_cache_metadata_atomic(&dir, &entry)?;

    let found = find_valid_cached_entry(&dir, &key, Some(&expected_sha))?;
    let Some((found_entry, found_path)) = found else {
        panic!("expected cache hit");
    };
    assert_eq!(
        found_entry.distro_id.as_deref(),
        Some("debian-trixie-arm64")
    );
    assert_eq!(found_path, archive_path);

    // Mismatched expected SHA invalidates cache hit cleanly.
    let other_sha = "0".repeat(64);
    assert!(find_valid_cached_entry(&dir, &key, Some(&other_sha))?.is_none());

    let summary = list_cache_summary(&dir)?;
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(
        summary.total_bytes,
        u64::try_from(payload.len()).unwrap_or(0)
    );

    let cleared = clear_cache_dir(&dir)?;
    assert_eq!(cleared.removed_entries, 1);
    assert!(list_cache_summary(&dir)?.entries.is_empty());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn resolve_cache_file_rejects_traversal() {
    let dir = Path::new("/tmp/strata-cache");
    assert!(resolve_cache_file(dir, "../escape.tar.gz").is_err());
    assert!(resolve_cache_file(dir, "nested/file.tar.gz").is_err());
    assert!(resolve_cache_file(dir, "ok.tar.gz").is_ok());
}
