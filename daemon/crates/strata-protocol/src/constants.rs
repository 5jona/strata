//! Single source of truth for Strata module, path, plugin, and runtime constants.

pub use crate::generated::constants::kernel_diag_paths;
pub use crate::generated::constants::paths::*;
pub use crate::generated::constants::protocol::*;

/// Fallback public DNS resolvers written after active Android DNS properties.
pub const DEFAULT_DNS_SERVERS: [&str; 3] = ["223.5.5.5", "1.1.1.1", "8.8.8.8"];

/// Default character devices passed through to the primary container.
pub const DEFAULT_EXTRA_CHAR_DEVS: [&str; 1] = [DEFAULT_EXTRA_CHAR_DEV];

/// Canonical read-only kernel diagnostic mount paths (opt-in via `strata config set-kernel-diag on`).
pub const KERNEL_DIAG_MOUNT_PATHS: [&str; 3] = [
    kernel_diag_paths::PSTORE,
    kernel_diag_paths::TRACING,
    kernel_diag_paths::BPF,
];

/// Canonical user-agnostic baseline environment variables applied across container init,
/// `strata enter`/`exec`, `TaskRunner`, `ServiceSupervisor`, and login shells.
/// User-specific `HOME`, `USER`, `LOGNAME`, `XDG_*`, and user `PATH` entries are resolved
/// dynamically via `user_container_env`.
pub const CANONICAL_CONTAINER_ENV: [(&str, &str); 6] = [
    ("LANG", "C.UTF-8"),
    ("LC_ALL", "C.UTF-8"),
    ("COLORTERM", "truecolor"),
    ("PATH", DEFAULT_CONTAINER_PATH),
    ("UV_LINK_MODE", "copy"),
    ("PIP_DISABLE_PIP_VERSION_CHECK", "1"),
];

/// Builds dynamic user-specific environment variables (`HOME`, `USER`, `LOGNAME`, `XDG_*`, and `PATH`)
/// for the given container login user and home directory.
#[must_use]
pub fn user_container_env(user: &str, home: &str) -> Vec<(String, String)> {
    let trimmed_home = home.trim_end_matches('/');
    let base_home = if trimmed_home.is_empty() {
        "/"
    } else {
        trimmed_home
    };
    let path = format!(
        "{base_home}/.local/share/mise/shims:{base_home}/.local/bin:{base_home}/.cargo/bin:{DEFAULT_CONTAINER_PATH}"
    );
    vec![
        ("HOME".to_owned(), home.to_owned()),
        ("USER".to_owned(), user.to_owned()),
        ("LOGNAME".to_owned(), user.to_owned()),
        ("PATH".to_owned(), path),
        ("XDG_CONFIG_HOME".to_owned(), format!("{base_home}/.config")),
        (
            "XDG_DATA_HOME".to_owned(),
            format!("{base_home}/.local/share"),
        ),
        ("XDG_CACHE_HOME".to_owned(), format!("{base_home}/.cache")),
        (
            "XDG_STATE_HOME".to_owned(),
            format!("{base_home}/.local/state"),
        ),
    ]
}

/// Returns the per-container host directory bind-mounted at `/run/strata/bridge/` inside the container.
#[must_use]
pub fn container_bridge_host_dir(container_id: &str) -> String {
    format!("{DEFAULT_BRIDGE_DIR}/{container_id}")
}

/// Returns the host-side Unix socket path inside `container_bridge_host_dir`.
#[must_use]
pub fn container_bridge_host_sock(container_id: &str) -> String {
    format!("{DEFAULT_BRIDGE_DIR}/{container_id}/host-exec.sock")
}
