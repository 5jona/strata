//! Dynamic, non-blocking WSL SSH public key discovery (runtime Windows enumeration, pure testable core).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::{LocalSshPublicKey, scan_ssh_dir_with_source};

const INTERNAL_WSL_DISTROS: &[&str] = &["docker-desktop", "docker-desktop-data"];

/// Decodes `wsl.exe` stdout bytes supporting both UTF-16LE (with or without BOM) and UTF-8.
pub fn decode_wsl_output(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }

    let decoded = if bytes.starts_with(&[0xFF, 0xFE]) {
        decode_utf16le(&bytes[2..])
    } else if looks_like_utf16le(bytes) {
        decode_utf16le(bytes)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };

    decoded.trim_start_matches('\u{FEFF}').to_owned()
}

fn looks_like_utf16le(bytes: &[u8]) -> bool {
    if bytes.len() < 2 || !bytes.len().is_multiple_of(2) {
        return false;
    }
    let odd_nulls = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    odd_nulls * 4 >= bytes.len()
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    String::from_utf16_lossy(&units)
}

/// Parses `wsl.exe --list --quiet` output into unique user distribution names,
/// skipping empty lines, error banners, and internal container-runtime distros.
pub fn parse_wsl_distro_list(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut distros = Vec::new();

    for line in raw.lines() {
        let trimmed =
            line.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}' || c == '\0');
        if trimmed.is_empty() || is_ignored_wsl_line(trimmed) {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            distros.push(trimmed.to_owned());
        }
    }
    distros
}

fn is_ignored_wsl_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if INTERNAL_WSL_DISTROS.iter().any(|&d| lower == d) {
        return true;
    }
    if line.contains(':') || line.contains('\\') || line.contains('/') {
        return true;
    }
    lower.starts_with("windows subsystem")
        || lower.starts_with("error")
        || lower.starts_with("there is no distribution")
        || line.starts_with("适用于")
        || line.ends_with('.')
        || line.ends_with('。')
}

/// Scans `<root>/home/*/.ssh` and `<root>/root/.ssh` across provided `(distro, root_path)` pairs.
pub fn list_wsl_ssh_pubkeys_from_roots(roots: &[(&str, PathBuf)]) -> Vec<LocalSshPublicKey> {
    let mut keys = Vec::new();
    for (distro, root) in roots {
        let source = format!("WSL ({distro})");
        for ssh_dir in collect_wsl_ssh_dirs(root) {
            keys.extend(scan_ssh_dir_with_source(&ssh_dir, &source));
        }
    }
    keys
}

fn collect_wsl_ssh_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home_dir = root.join("home");
    if let Ok(entries) = fs::read_dir(&home_dir) {
        let mut user_dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        user_dirs.sort();
        for user_dir in user_dirs {
            dirs.push(user_dir.join(".ssh"));
        }
    }
    dirs.push(root.join("root").join(".ssh"));
    dirs
}

/// Discovers SSH public keys from installed WSL distributions on Windows within a bounded timeout.
#[cfg(target_os = "windows")]
pub fn discover_wsl_ssh_pubkeys() -> Vec<LocalSshPublicKey> {
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    const TOTAL_BUDGET: Duration = Duration::from_millis(2500);
    const LIST_BUDGET: Duration = Duration::from_millis(1500);

    let deadline = Instant::now() + TOTAL_BUDGET;
    let collected = Arc::new(Mutex::new(Vec::new()));
    let collected_ref = Arc::clone(&collected);
    let (done_tx, done_rx) = mpsc::channel();

    std::thread::spawn(move || {
        let distros = list_wsl_distros_bounded(LIST_BUDGET);
        for distro in distros.into_iter().take(16) {
            if Instant::now() >= deadline {
                break;
            }
            if let Some(root) = resolve_wsl_unc_root(&distro) {
                let found = list_wsl_ssh_pubkeys_from_roots(&[(&distro, root)]);
                if !found.is_empty()
                    && let Ok(mut guard) = collected_ref.lock()
                {
                    guard.extend(found);
                }
            }
        }
        let _ = done_tx.send(());
    });

    let remaining = deadline.saturating_duration_since(Instant::now());
    let _ = done_rx.recv_timeout(remaining);
    collected.lock().map(|g| g.clone()).unwrap_or_default()
}

#[cfg(target_os = "windows")]
fn list_wsl_distros_bounded(timeout: std::time::Duration) -> Vec<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Ok(child) = Command::new("wsl.exe")
        .args(["--list", "--quiet"])
        .env("WSL_UTF8", "1")
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let out = child.wait_with_output();
        let _ = tx.send(out);
    });

    match rx.recv_timeout(timeout) {
        Ok(Ok(output)) if output.status.success() => {
            let decoded = decode_wsl_output(&output.stdout);
            parse_wsl_distro_list(&decoded)
        }
        _ => Vec::new(),
    }
}

#[cfg(target_os = "windows")]
fn resolve_wsl_unc_root(distro: &str) -> Option<PathBuf> {
    for prefix in [r"\\wsl.localhost", r"\\wsl$"] {
        let candidate = PathBuf::from(format!(r"{prefix}\{distro}"));
        if fs::read_dir(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    None
}

/// Non-Windows targets have no WSL runtime to enumerate.
#[cfg(not(target_os = "windows"))]
pub fn discover_wsl_ssh_pubkeys() -> Vec<LocalSshPublicKey> {
    Vec::new()
}
