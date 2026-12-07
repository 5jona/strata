//! Resolves the active container user (`defaultUser`) and `$HOME` paths for toolchain actions.

use strata_protocol::ContainerConfig;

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
