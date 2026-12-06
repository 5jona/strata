//! Passive-discovery tool group classification for `mise` runtimes and core OS plumbing.

use strata_protocol::rpc::ToolGroupKind;

/// Maps discovered `mise` tool identifiers to `ToolGroupKind`.
#[must_use]
pub(super) fn classify_mise_tool_group(name: &str) -> ToolGroupKind {
    match name {
        "python" | "node" | "rust" | "go" | "bun" | "uv" | "ruby" | "java" | "deno" | "zig" => {
            ToolGroupKind::MiseRuntimes
        }
        "zsh" | "fish" | "nu" | "nushell" | "starship" | "zoxide" | "eza" | "carapace" => {
            ToolGroupKind::Shell
        }
        "strace" | "tcpdump" | "bpftrace" | "sqlite3" | "mitmproxy" => ToolGroupKind::Diagnostics,
        _ => ToolGroupKind::CliDev,
    }
}

/// Returns `true` for container/OS plumbing packages hidden from the user tools view.
#[must_use]
pub(super) fn is_core_system_package(name: &str) -> bool {
    matches!(
        name,
        "openssh-server"
            | "openssh-sftp-server"
            | "openssh-client"
            | "openssh"
            | "sudo"
            | "ca-certificates"
            | "systemd"
            | "systemd-resolved"
            | "iproute2"
            | "libc6"
            | "libc-bin"
            | "bash"
            | "dash"
            | "apt"
            | "dpkg"
            | "coreutils"
            | "util-linux"
            | "alpine-base"
            | "busybox"
            | "musl"
            | "fuse3"
    ) || name.starts_with("systemd-")
        || name.starts_with("language-pack-")
}
