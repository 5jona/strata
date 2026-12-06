//! Resolves the active container user (`defaultUser`) and `$HOME` paths for toolchain actions.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use strata_protocol::ContainerConfig;
use strata_sys::rootfs_io::RootDir;

use crate::tools::versions_parse::validate_safe_container_path;

pub(super) const LEGACY_MISE_CONFIG: &str = "/etc/strata/mise/config.toml";

/// Returns the container's active default login user (`"root"` when unset or `"root"`).
#[must_use]
pub(super) fn resolve_tool_user(cfg: &ContainerConfig) -> &str {
    let trimmed = cfg.default_user.trim();
    if trimmed.is_empty() { "root" } else { trimmed }
}

/// Returns the home directory path inside the container for [`resolve_tool_user`].
#[must_use]
pub(super) fn resolve_tool_home(cfg: &ContainerConfig) -> String {
    let user = resolve_tool_user(cfg);
    if user == "root" {
        "/root".to_owned()
    } else {
        format!("/home/{user}")
    }
}

/// Returns the rootfs-relative directory path (no leading `/`) for `home`.
#[must_use]
pub(super) fn tool_home_rel(home: &str) -> &str {
    home.trim_start_matches('/')
}

/// Returns a subpath inside the container relative to `home` without a leading `/`.
#[must_use]
pub(super) fn home_rel_subpath(home: &str, suffix: &str) -> String {
    let base = tool_home_rel(home).trim_end_matches('/');
    let tail = suffix.trim_start_matches('/');
    if base.is_empty() {
        tail.to_owned()
    } else {
        format!("{base}/{tail}")
    }
}

/// Returns `<home>/.config/mise/config.toml` for the active container user.
#[must_use]
pub(super) fn default_mise_config_path(home: &str) -> String {
    format!("{}/.config/mise/config.toml", home.trim_end_matches('/'))
}

/// Candidate `mise` executable paths prioritized by user home, then system/Strata paths.
#[must_use]
pub(super) fn mise_bin_candidates(home: &str) -> Vec<String> {
    let base = home.trim_end_matches('/');
    vec![
        format!("{base}/.local/bin/mise"),
        "/usr/local/bin/mise".to_owned(),
        "/usr/bin/mise".to_owned(),
        "/opt/strata/bin/mise".to_owned(),
        format!("{base}/.cargo/bin/mise"),
    ]
}

/// Candidate `uv` executable paths prioritized by user home, then system/Strata paths.
#[must_use]
pub(super) fn uv_bin_candidates(home: &str) -> Vec<String> {
    let base = home.trim_end_matches('/');
    vec![
        format!("{base}/.local/bin/uv"),
        format!("{base}/.local/share/mise/shims/uv"),
        "/usr/local/bin/uv".to_owned(),
        "/usr/bin/uv".to_owned(),
        "/opt/strata/bin/uv".to_owned(),
        format!("{base}/.cargo/bin/uv"),
    ]
}

/// Collects discovered and standard user/legacy `mise` config paths existing inside `root`.
pub(super) fn collect_config_paths(
    root: &RootDir,
    user_home: &str,
    discovered: &[String],
) -> Vec<String> {
    let mut set = BTreeSet::new();
    for p in discovered {
        if validate_safe_container_path(p).is_ok() {
            set.insert(p.clone());
        }
    }
    let user_cfg = default_mise_config_path(user_home);
    for cand in [user_cfg.as_str(), LEGACY_MISE_CONFIG] {
        if root
            .open_file_ro_nofollow(Path::new(cand.trim_start_matches('/')))
            .is_ok()
        {
            set.insert(cand.to_owned());
        }
    }
    set.into_iter().collect()
}

/// Resolves the active `mise` config path prioritizing explicit request, discovered live paths,
/// then the container user's `$HOME/.config/mise/config.toml` or `/etc/strata/mise/config.toml`.
pub(super) fn resolve_active_config_path(
    root: &RootDir,
    user_home: &str,
    requested: Option<&str>,
    discovered: &[String],
) -> String {
    if let Some(req) = requested {
        return req.to_owned();
    }
    for p in discovered {
        if validate_safe_container_path(p).is_ok() {
            return p.clone();
        }
    }
    let user_cfg = default_mise_config_path(user_home);
    for cand in [user_cfg.as_str(), LEGACY_MISE_CONFIG] {
        if root
            .open_file_ro_nofollow(Path::new(cand.trim_start_matches('/')))
            .is_ok()
        {
            return cand.to_owned();
        }
    }
    user_cfg
}

fn path_under_home(home: &str, rel_path: &Path) -> bool {
    let base = tool_home_rel(home).trim_end_matches('/');
    !base.is_empty()
        && rel_path
            .to_str()
            .is_some_and(|s| s == base || s.starts_with(&format!("{base}/")))
}

/// Aligns ownership of a newly written file (and `.config`/`.config/mise` inside `user_home`)
/// to match `user_home`'s host UID/GID when written from host UID 0.
pub(super) fn sync_user_path_ownership(mount_dir: &Path, user_home: &str, rel_file: &Path) {
    if !path_under_home(user_home, rel_file) {
        return;
    }
    let home_abs = mount_dir.join(tool_home_rel(user_home));
    let Ok(home_meta) = fs::symlink_metadata(&home_abs) else {
        return;
    };
    let (uid, gid) = (home_meta.uid(), home_meta.gid());
    if uid == 0 && gid == 0 {
        return;
    }
    for rel in [
        Path::new(&home_rel_subpath(user_home, ".config")),
        Path::new(&home_rel_subpath(user_home, ".config/mise")),
        rel_file,
    ] {
        let target = mount_dir.join(rel);
        if let Ok(meta) = fs::symlink_metadata(&target)
            && !meta.file_type().is_symlink()
            && let Ok(c_path) = CString::new(target.as_os_str().as_bytes())
        {
            // SAFETY: `c_path` is a valid NUL-terminated filesystem path checked not to be a symlink.
            let _ = unsafe { libc::lchown(c_path.as_ptr(), uid, gid) };
        }
    }
}
