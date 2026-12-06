//! Synchronization of container DNS, Android `host.env`, bridge scripts, SSH keys, and log tails.

mod android_groups;
mod debug_tools;
pub mod layout;
mod ssh_keys;

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use strata_protocol::ContainerConfig;
use strata_sys::{net, procfs, rootfs_io::RootDir};

use crate::error::{RuntimeError, RuntimeResult};
use debug_tools::sync_strata_debug_binary;
pub use ssh_keys::{
    add_ssh_keys, add_ssh_keys_for_user, list_ssh_keys, remove_ssh_keys, remove_ssh_keys_for_user,
    sync_sshd_port_config,
};

const MAX_LOG_TAIL_READ_BYTES: u64 = 256 * 1024;

/// Synchronizes `/etc/resolv.conf`, `/etc/strata/host.env` (symlinked at `/run/strata/host.env`),
/// `host-exec`, `sshd` port drop-ins, and the static musl `strata-debug` binary inside a mounted rootfs.
pub fn sync_container_runtime_files(
    mount_dir: &Path,
    cfg: &ContainerConfig,
    module_dir: Option<&Path>,
) -> RuntimeResult<()> {
    let root = RootDir::open(mount_dir).map_err(RuntimeError::from_sys)?;
    root.ensure_dir(Path::new("etc"), 0o755)
        .map_err(RuntimeError::from_sys)?;
    root.ensure_dir(Path::new("etc/strata"), 0o755)
        .map_err(RuntimeError::from_sys)?;
    root.ensure_dir(Path::new("run/strata"), 0o755)
        .map_err(RuntimeError::from_sys)?;
    root.ensure_dir(Path::new("usr/local/bin"), 0o755)
        .map_err(RuntimeError::from_sys)?;

    let resolv = render_container_resolv_conf(cfg);
    root.sync_bytes_if_changed(resolv.as_bytes(), Path::new("etc/resolv.conf"), 0o644)
        .map_err(RuntimeError::from_sys)?;

    let classpath = procfs::read_android_classpath_env();
    let host_env = render_host_env(&classpath);
    root.sync_bytes_if_changed(host_env.as_bytes(), Path::new("etc/strata/host.env"), 0o644)
        .map_err(RuntimeError::from_sys)?;
    root.sync_bytes_if_changed(host_env.as_bytes(), Path::new("run/strata/host.env"), 0o644)
        .map_err(RuntimeError::from_sys)?;

    layout::sync_container_layout(&root)?;
    sync_container_identity(&root, cfg)?;
    android_groups::sync_android_groups(&root, &cfg.default_user)?;
    sync_sshd_port_config(&root, cfg)?;

    if let Some(mod_root) = module_dir {
        let host_exec_src = mod_root.join("container/host-exec");
        if let Ok(bytes) = fs::read(&host_exec_src) {
            root.sync_bytes_if_changed(&bytes, Path::new("usr/local/bin/host-exec"), 0o755)
                .map_err(RuntimeError::from_sys)?;
        }
        sync_strata_debug_binary(mod_root, &root)?;
    }

    Ok(())
}

/// Synchronizes only `/etc/resolv.conf` inside a mounted container rootfs when DNS changes.
pub fn sync_container_dns(mount_dir: &Path, cfg: &ContainerConfig) -> RuntimeResult<bool> {
    let root = RootDir::open(mount_dir).map_err(RuntimeError::from_sys)?;
    root.ensure_dir(Path::new("etc"), 0o755)
        .map_err(RuntimeError::from_sys)?;
    let resolv = render_container_resolv_conf(cfg);
    root.sync_bytes_if_changed(resolv.as_bytes(), Path::new("etc/resolv.conf"), 0o644)
        .map_err(RuntimeError::from_sys)
}

fn render_container_resolv_conf(cfg: &ContainerConfig) -> String {
    if !cfg.host_runtime {
        // Isolated NET_NS routes all DNS queries through the host `uid=0` gateway forwarder
        // so Android DNS updates and upstream socket resolution work without touching rootfs.
        return "# Managed by Strata (host uid=0 DNS gateway)\nnameserver 10.200.0.1\n".to_owned();
    }
    let android_dns = if cfg.sync_android_dns {
        net::read_android_dns_servers()
    } else {
        Vec::new()
    };
    render_resolv_conf(&android_dns, &cfg.dns_servers)
}

/// Renders deduplicated `/etc/resolv.conf` prioritizing active Android DNS resolvers.
#[must_use]
pub fn render_resolv_conf(android_dns: &[String], fallback_dns: &[String]) -> String {
    let mut seen = Vec::new();
    let mut out = String::new();
    for server in android_dns.iter().chain(fallback_dns.iter()) {
        let trimmed = server.trim();
        if trimmed.is_empty() || seen.iter().any(|s| s == trimmed) {
            continue;
        }
        seen.push(trimmed.to_owned());
        out.push_str("nameserver ");
        out.push_str(trimmed);
        out.push('\n');
    }
    out
}

/// Renders `/etc/strata/host.env` (symlinked at `/run/strata/host.env`) used by `host-exec`.
#[must_use]
pub fn render_host_env(classpath_pairs: &[(String, String)]) -> String {
    let env_or = |key: &str, default: &str| -> String {
        std::env::var(key)
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| default.to_owned())
    };

    let mut lines = vec![
        "PATH=/product/bin:/apex/com.android.runtime/bin:/apex/com.android.art/bin:/apex/com.android.virt/bin:/system_ext/bin:/system/bin:/system/xbin:/odm/bin:/vendor/bin:/vendor/xbin:/data/adb/ksu/bin".to_owned(),
        format!("ANDROID_ROOT={}", env_or("ANDROID_ROOT", "/system")),
        format!("ANDROID_DATA={}", env_or("ANDROID_DATA", "/data")),
        format!("ANDROID_STORAGE={}", env_or("ANDROID_STORAGE", "/storage")),
        format!(
            "ANDROID_ART_ROOT={}",
            env_or("ANDROID_ART_ROOT", "/apex/com.android.art")
        ),
        format!(
            "ANDROID_I18N_ROOT={}",
            env_or("ANDROID_I18N_ROOT", "/apex/com.android.i18n")
        ),
        format!(
            "ANDROID_TZDATA_ROOT={}",
            env_or("ANDROID_TZDATA_ROOT", "/apex/com.android.tzdata")
        ),
        format!(
            "ANDROID_ASSETS={}",
            env_or("ANDROID_ASSETS", "/system/app")
        ),
        format!(
            "EXTERNAL_STORAGE={}",
            env_or("EXTERNAL_STORAGE", "/sdcard")
        ),
        "TMPDIR=/data/local/tmp".to_owned(),
        "HOME=/".to_owned(),
        "USER=root".to_owned(),
    ];

    for (key, val) in classpath_pairs {
        if !key.is_empty() && !val.is_empty() && !val.contains('\n') {
            lines.push(format!("{key}={val}"));
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn sync_container_identity(root: &RootDir, cfg: &ContainerConfig) -> RuntimeResult<()> {
    let raw_hostname = cfg.hostname.trim();
    let existing_hostname = if raw_hostname.is_empty() {
        root.read_file(Path::new("etc/hostname"))
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let hostname = if !raw_hostname.is_empty() {
        raw_hostname
    } else if !existing_hostname.is_empty() {
        existing_hostname.as_str()
    } else {
        "strata"
    };
    let hostname_content = format!("{hostname}\n");
    root.sync_bytes_if_changed(
        hostname_content.as_bytes(),
        Path::new("etc/hostname"),
        0o644,
    )
    .map_err(RuntimeError::from_sys)?;

    let existing_hosts = root
        .read_file(Path::new("etc/hosts"))
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let hosts_content = render_etc_hosts(&existing_hosts, hostname);
    root.sync_bytes_if_changed(hosts_content.as_bytes(), Path::new("etc/hosts"), 0o644)
        .map_err(RuntimeError::from_sys)?;
    Ok(())
}

/// Renders `/etc/hosts` ensuring `localhost` and `127.0.1.1 <hostname>` resolve cleanly,
/// stripping unexpanded LXC placeholders (`LXC_NAME` / `LXCNAME`) while keeping custom lines.
#[must_use]
pub fn render_etc_hosts(existing: &str, hostname: &str) -> String {
    let host = hostname.trim();
    let mut lines = Vec::new();
    lines.push("127.0.0.1\tlocalhost".to_owned());
    if !host.is_empty() && host != "localhost" {
        lines.push(format!("127.0.1.1\t{host}"));
    }

    let mut has_ipv6_localhost = false;
    for raw in existing.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        if tokens.contains(&"LXC_NAME") || tokens.contains(&"LXCNAME") {
            continue;
        }
        if tokens[0] == "127.0.1.1" {
            continue;
        }
        if tokens[0] == "127.0.0.1" && tokens.get(1) == Some(&"localhost") && tokens.len() <= 3 {
            continue;
        }
        if tokens[0] == "::1" {
            has_ipv6_localhost = true;
        }
        lines.push(raw.to_owned());
    }

    if !has_ipv6_localhost {
        lines.push("::1\t\tlocalhost ip6-localhost ip6-loopback".to_owned());
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Returns the last `max_lines` lines of `log_path` without loading unbounded memory.
#[must_use]
pub fn read_log_tail(log_path: &Path, max_lines: usize) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let Ok(mut file) = fs::File::open(log_path) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    let len = meta.len();
    let truncated_start = len > MAX_LOG_TAIL_READ_BYTES;
    if truncated_start
        && file
            .seek(SeekFrom::Start(len - MAX_LOG_TAIL_READ_BYTES))
            .is_err()
    {
        return Vec::new();
    }
    let mut raw = Vec::with_capacity(len.min(MAX_LOG_TAIL_READ_BYTES) as usize);
    if file
        .take(MAX_LOG_TAIL_READ_BYTES)
        .read_to_end(&mut raw)
        .is_err()
    {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&raw);
    let slice = match (truncated_start, text.find('\n')) {
        (true, Some(pos)) => &text[pos + 1..],
        _ => &text,
    };
    let all: Vec<&str> = slice.lines().collect();
    let start = all.len().saturating_sub(max_lines);
    all[start..].iter().map(|s| (*s).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_deduplicated_resolv_conf_and_host_env() {
        let resolv = render_resolv_conf(
            &["192.0.2.53".to_owned(), "1.1.1.1".to_owned()],
            &["1.1.1.1".to_owned(), "8.8.8.8".to_owned()],
        );
        assert_eq!(
            resolv,
            "nameserver 192.0.2.53\nnameserver 1.1.1.1\nnameserver 8.8.8.8\n"
        );

        let env = render_host_env(&[("BOOTCLASSPATH".to_owned(), "/apex/core.jar".to_owned())]);
        assert!(env.contains("BOOTCLASSPATH=/apex/core.jar\n"));
        assert!(env.contains("TMPDIR=/data/local/tmp\n"));
    }

    #[test]
    fn syncs_host_exec_and_static_strata_debug_binary() {
        let base = std::env::temp_dir().join(format!("strata-sync-test-{}", std::process::id()));
        let mod_root = base.join("mod");
        let mnt = base.join("mnt");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(mod_root.join("bin")).expect("create mod bin");
        fs::create_dir_all(mod_root.join("container")).expect("create mod container");
        fs::create_dir_all(mnt.join("usr/local/bin")).expect("create mnt bin");
        fs::write(mod_root.join("container/host-exec"), b"#!/bin/sh\n").expect("write host-exec");
        fs::write(mod_root.join("bin/strata-debug"), b"\x7fELF-static").expect("write binary");

        let mut cfg = ContainerConfig::default_for_id("main");
        cfg.sync_android_dns = false;
        sync_container_runtime_files(&mnt, &cfg, Some(&mod_root)).expect("sync");

        assert!(mnt.join("usr/local/bin/host-exec").is_file());
        assert!(mnt.join("etc/strata/host.env").is_file());
        assert_eq!(
            fs::read(mnt.join("usr/local/bin/strata-debug")).expect("read strata-debug"),
            b"\x7fELF-static"
        );
        assert_eq!(
            fs::read_to_string(mnt.join("etc/hostname")).expect("read hostname"),
            "strata-main\n"
        );
        let hosts = fs::read_to_string(mnt.join("etc/hosts")).expect("read hosts");
        assert!(hosts.contains("127.0.0.1\tlocalhost\n"));
        assert!(hosts.contains("127.0.1.1\tstrata-main\n"));
        let resolv = fs::read_to_string(mnt.join("etc/resolv.conf")).expect("read resolv");
        assert!(resolv.contains("nameserver 10.200.0.1\n"));

        cfg.host_runtime = true;
        sync_container_dns(&mnt, &cfg).expect("sync host_runtime dns");
        let host_resolv =
            fs::read_to_string(mnt.join("etc/resolv.conf")).expect("read host resolv");
        assert!(!host_resolv.contains("10.200.0.1"));
        assert!(host_resolv.contains("nameserver 1.1.1.1\n"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn render_etc_hosts_replaces_lxc_placeholder_and_preserves_custom_entries() {
        let raw = "127.0.1.1\tLXC_NAME\n127.0.0.1\tlocalhost\n::1\t\tlocalhost ip6-localhost\n192.0.2.10\tapp-host.invalid\n";
        let rendered = render_etc_hosts(raw, "devbox");
        assert!(!rendered.contains("LXC_NAME"));
        assert!(rendered.contains("127.0.1.1\tdevbox\n"));
        assert!(rendered.contains("192.0.2.10\tapp-host.invalid\n"));
        assert!(rendered.contains("::1\t\tlocalhost ip6-localhost\n"));
    }
}
