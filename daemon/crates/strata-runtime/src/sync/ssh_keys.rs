//! Authorized SSH key inspection, deduplicated append/removal across `root` and `defaultUser`,
//! and OpenSSH `sshd_config.d` / `systemd ssh.socket` port configuration sync.

use std::fmt::Write as _;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use sha2::{Digest, Sha256};
use strata_protocol::ContainerConfig;
use strata_sys::rootfs_io::RootDir;

use crate::error::{RuntimeError, RuntimeResult};

const ROOT_AUTHORIZED_KEYS_REL: &str = "root/.ssh/authorized_keys";

/// Reads authorized SSH public keys from `<mount_dir>/root/.ssh/authorized_keys` safely within root.
pub fn list_ssh_keys(mount_dir: &Path) -> RuntimeResult<Vec<String>> {
    let root = RootDir::open(mount_dir).map_err(RuntimeError::from_sys)?;
    match root.read_file(Path::new(ROOT_AUTHORIZED_KEYS_REL)) {
        Ok(bytes) => Ok(parse_ssh_keys(&String::from_utf8_lossy(&bytes))),
        Err(strata_sys::SysError::PathIo { source, .. })
            if source.kind() == ErrorKind::NotFound =>
        {
            Ok(Vec::new())
        }
        Err(err) => Err(RuntimeError::from_sys(err)),
    }
}

/// Appends SSH keys to `/root/.ssh/authorized_keys`.
pub fn add_ssh_keys(mount_dir: &Path, input: &str) -> RuntimeResult<(Vec<String>, usize)> {
    add_ssh_keys_for_user(mount_dir, input, "root")
}

/// Appends SSH keys to `/root/.ssh/authorized_keys` AND `/home/<defaultUser>/.ssh/authorized_keys`.
pub fn add_ssh_keys_for_user(
    mount_dir: &Path,
    input: &str,
    default_user: &str,
) -> RuntimeResult<(Vec<String>, usize)> {
    let root = RootDir::open(mount_dir).map_err(RuntimeError::from_sys)?;
    root.ensure_dir(Path::new("root/.ssh"), 0o700)
        .map_err(RuntimeError::from_sys)?;

    let mut keys = list_ssh_keys(mount_dir)?;
    let mut added = 0;
    for raw_line in input.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !keys.iter().any(|k| k == trimmed) {
            keys.push(trimmed.to_owned());
            added += 1;
        }
    }

    let rendered = render_keys(&keys);
    root.write_atomic(
        Path::new(ROOT_AUTHORIZED_KEYS_REL),
        rendered.as_bytes(),
        0o600,
    )
    .map_err(RuntimeError::from_sys)?;

    sync_default_user_keys(mount_dir, &root, default_user, &rendered)?;
    Ok((keys, added))
}

/// Removes matching SSH keys from `/root/.ssh/authorized_keys`.
pub fn remove_ssh_keys(
    mount_dir: &Path,
    key_or_fingerprint: &str,
) -> RuntimeResult<(Vec<String>, usize)> {
    remove_ssh_keys_for_user(mount_dir, key_or_fingerprint, "root")
}

/// Removes matching SSH keys from `/root/.ssh/authorized_keys` AND `/home/<defaultUser>/.ssh/authorized_keys`.
pub fn remove_ssh_keys_for_user(
    mount_dir: &Path,
    key_or_fingerprint: &str,
    default_user: &str,
) -> RuntimeResult<(Vec<String>, usize)> {
    let needle = key_or_fingerprint.trim();
    if needle.is_empty() {
        return Err(RuntimeError::InvalidArgument(
            "fingerprintOrKey must not be empty".to_owned(),
        ));
    }
    let root = RootDir::open(mount_dir).map_err(RuntimeError::from_sys)?;
    let keys = list_ssh_keys(mount_dir)?;
    let mut kept = Vec::with_capacity(keys.len());
    let mut removed = 0;
    let needle_unpadded = needle.trim_end_matches('=');

    for key in keys {
        let blob = extract_ssh_key_blob(&key);
        let matched = key == needle
            || blob.is_some_and(|b| b == needle)
            || blob
                .and_then(openssh_sha256_fingerprint)
                .is_some_and(|fp| fp == needle || fp == needle_unpadded)
            || blob
                .map(legacy_blob_sha256_hex)
                .is_some_and(|fp| fp.eq_ignore_ascii_case(needle));
        if matched {
            removed += 1;
        } else {
            kept.push(key);
        }
    }
    if removed > 0 {
        let rendered = render_keys(&kept);
        root.write_atomic(
            Path::new(ROOT_AUTHORIZED_KEYS_REL),
            rendered.as_bytes(),
            0o600,
        )
        .map_err(RuntimeError::from_sys)?;
        sync_default_user_keys(mount_dir, &root, default_user, &rendered)?;
    }
    Ok((kept, removed))
}

/// Syncs `/etc/ssh/sshd_config.d/90-strata.conf` and `/etc/systemd/system/ssh.socket.d/override.conf`
/// so OpenSSH `sshd` and Ubuntu 24.04 `systemd` socket activation listen on `cfg.ssh.port`.
pub fn sync_sshd_port_config(root: &RootDir, cfg: &ContainerConfig) -> RuntimeResult<()> {
    if !cfg.ssh.enabled {
        return Ok(());
    }
    root.ensure_dir(Path::new("etc/ssh/sshd_config.d"), 0o755)
        .map_err(RuntimeError::from_sys)?;
    let listen_addr = if !cfg.host_runtime || cfg.ssh.listen_addr.trim().is_empty() {
        "0.0.0.0"
    } else {
        cfg.ssh.listen_addr.trim()
    };
    let sshd_conf = format!(
        "# Managed by Strata\n\
Port {}\n\
ListenAddress {}\n\
PermitRootLogin prohibit-password\n\
PubkeyAuthentication yes\n\
PasswordAuthentication no\n\
UseDNS no\n",
        cfg.ssh.port, listen_addr
    );
    root.sync_bytes_if_changed(
        sshd_conf.as_bytes(),
        Path::new("etc/ssh/sshd_config.d/90-strata.conf"),
        0o644,
    )
    .map_err(RuntimeError::from_sys)?;

    root.ensure_dir(Path::new("etc/systemd/system/ssh.socket.d"), 0o755)
        .map_err(RuntimeError::from_sys)?;
    let socket_override = format!(
        "# Managed by Strata\n[Socket]\nListenStream=\nListenStream={}:{}\n",
        listen_addr, cfg.ssh.port
    );
    root.sync_bytes_if_changed(
        socket_override.as_bytes(),
        Path::new("etc/systemd/system/ssh.socket.d/override.conf"),
        0o644,
    )
    .map_err(RuntimeError::from_sys)?;
    Ok(())
}

fn sync_default_user_keys(
    mount_dir: &Path,
    root: &RootDir,
    default_user: &str,
    rendered: &str,
) -> RuntimeResult<()> {
    let user = default_user.trim();
    if user.is_empty() || user == "root" {
        return Ok(());
    }
    let home_rel = format!("home/{user}");
    if !root.is_dir(Path::new(&home_rel)) {
        return Ok(());
    }
    let ssh_dir_rel = format!("{home_rel}/.ssh");
    let keys_rel = format!("{ssh_dir_rel}/authorized_keys");
    root.ensure_dir(Path::new(&ssh_dir_rel), 0o700)
        .map_err(RuntimeError::from_sys)?;
    root.write_atomic(Path::new(&keys_rel), rendered.as_bytes(), 0o600)
        .map_err(RuntimeError::from_sys)?;

    if let Ok(home_meta) = fs::symlink_metadata(mount_dir.join(&home_rel)) {
        let uid = home_meta.uid();
        let gid = home_meta.gid();
        chown_path_raw(&mount_dir.join(&ssh_dir_rel), uid, gid);
        chown_path_raw(&mount_dir.join(&keys_rel), uid, gid);
    }
    Ok(())
}

fn chown_path_raw(path: &Path, uid: u32, gid: u32) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    if let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) {
        // SAFETY: `c_path` is a valid NUL-terminated path string.
        unsafe {
            libc::chown(c_path.as_ptr(), uid as libc::uid_t, gid as libc::gid_t);
        }
    }
}

fn render_keys(keys: &[String]) -> String {
    let mut rendered = keys.join("\n");
    if !rendered.is_empty() {
        rendered.push('\n');
    }
    rendered
}

fn parse_ssh_keys(content: &str) -> Vec<String> {
    content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(ToOwned::to_owned)
        .collect()
}

fn extract_ssh_key_blob(key_line: &str) -> Option<&str> {
    let mut rest = key_line.trim();
    while !rest.is_empty() {
        let (tok, after) = split_authorized_keys_token(rest);
        if is_ssh_key_type(tok) {
            return after.split_whitespace().next();
        }
        rest = after.trim_start();
    }
    None
}

fn split_authorized_keys_token(input: &str) -> (&str, &str) {
    let bytes = input.as_bytes();
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if b == b'\\' && in_quotes {
            escaped = true;
            continue;
        }
        if b == b'"' {
            in_quotes = !in_quotes;
            continue;
        }
        if !in_quotes && b.is_ascii_whitespace() {
            return (&input[..idx], &input[idx..]);
        }
    }
    (input, "")
}

fn is_ssh_key_type(tok: &str) -> bool {
    tok.starts_with("ssh-")
        || tok.starts_with("ecdsa-sha2-")
        || tok.starts_with("sk-ssh-")
        || tok.starts_with("sk-ecdsa-")
}

pub(super) fn openssh_sha256_fingerprint(blob_b64: &str) -> Option<String> {
    let raw = base64_decode(blob_b64)?;
    let digest = Sha256::digest(&raw);
    Some(format!("SHA256:{}", base64_encode_nopad(&digest)))
}

fn legacy_blob_sha256_hex(blob: &str) -> String {
    let digest = Sha256::digest(blob.as_bytes());
    let mut hex = String::with_capacity(7 + 64);
    hex.push_str("SHA256:");
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() || !clean.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    let (chunks, _) = clean.as_chunks::<4>();
    for chunk in chunks {
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] == b'=' {
            if chunk[3] != b'=' {
                return None;
            }
            break;
        }
        let c = b64_val(chunk[2])?;
        out.push((b << 4) | (c >> 2));
        if chunk[3] == b'=' {
            break;
        }
        let d = b64_val(chunk[3])?;
        out.push((c << 6) | d);
    }
    Some(out)
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64_encode_nopad(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_standard_openssh_sha256_fingerprint_and_syncs_default_user() {
        let base = std::env::temp_dir().join(format!("strata-ssh-fp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home/ubuntu")).expect("base");

        let raw_blob = b"\x00\x00\x00\x0bssh-ed25519\x00\x00\x00\x04test";
        let b64_blob = format!("{}=", base64_encode_nopad(raw_blob));
        let line = format!("command=\"/bin/echo hi\",no-pty ssh-ed25519 {b64_blob} ops@host");
        let fp = openssh_sha256_fingerprint(&b64_blob).expect("fp");

        let (keys, added) = add_ssh_keys_for_user(&base, &line, "ubuntu").expect("add");
        assert_eq!(added, 1);
        assert_eq!(keys.len(), 1);
        assert!(base.join("home/ubuntu/.ssh/authorized_keys").is_file());

        let (remaining, removed) =
            remove_ssh_keys_for_user(&base, &fp, "ubuntu").expect("remove by SHA256");
        assert_eq!(removed, 1);
        assert!(remaining.is_empty());

        let _ = fs::remove_dir_all(&base);
    }
}
