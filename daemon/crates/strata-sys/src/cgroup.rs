//! Android-compatible cgroup v2/v1 isolation, delegation, recursive teardown, and `oom_score_adj`.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use strata_protocol::constants::{CGROUP_V2_NAMESPACE, CGROUP_V2_ROOT};

use crate::error::{SysError, SysResult};

/// Known root cgroup `cgroup.procs` files across unified v2 and legacy Android v1 hierarchies.
const ROOT_CGROUP_PROCS: &[&str] = &[
    "/sys/fs/cgroup/cgroup.procs",
    "/dev/cpuctl/cgroup.procs",
    "/dev/cpuset/cgroup.procs",
    "/dev/freezer/cgroup.procs",
    "/dev/blkio/cgroup.procs",
];

const DELEGATED_CGROUP_FILES: &[&str] = &[
    "cgroup.procs",
    "cgroup.subtree_control",
    "cgroup.threads",
    "cgroup.events",
    "cgroup.freeze",
    "cgroup.kill",
];

/// Returns the canonical cgroup v2 directory path for a given container ID.
#[must_use]
pub fn container_cgroup_v2_path(container_id: &str) -> PathBuf {
    Path::new(CGROUP_V2_ROOT)
        .join(CGROUP_V2_NAMESPACE)
        .join(container_id)
}

/// Moves `pid` back to the root of unified v2 and Android legacy v1 cgroups so container
/// workloads and teardown helpers are detached from Android App cgroup throttling/freezing.
pub fn escape_to_root_cgroups(pid: u32) {
    let payload = format!("{pid}\n");
    for path in ROOT_CGROUP_PROCS {
        let p = Path::new(path);
        if p.exists() {
            let _ = fs::write(p, &payload);
        }
    }
}

/// Ensures `/sys/fs/cgroup/strata/<container_id>` exists when cgroup v2 is mounted.
pub fn ensure_container_cgroup(container_id: &str) -> SysResult<Option<PathBuf>> {
    let v2_root = Path::new(CGROUP_V2_ROOT);
    if !v2_root.join("cgroup.procs").exists() {
        return Ok(None);
    }
    let parent = v2_root.join(CGROUP_V2_NAMESPACE);
    fs::create_dir_all(&parent).map_err(|e| SysError::path_io("mkdir cgroup ns", &parent, e))?;
    let _ = fs::set_permissions(&parent, fs::Permissions::from_mode(0o755));

    let dir = parent.join(container_id);
    fs::create_dir_all(&dir).map_err(|e| SysError::path_io("mkdir container cgroup", &dir, e))?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o755));
    Ok(Some(dir))
}

/// Escapes legacy Android App v1 cgroups and moves `pid` into `/sys/fs/cgroup/strata/<id>`.
pub fn attach_pid_to_container_cgroup(container_id: &str, pid: u32) -> SysResult<Option<PathBuf>> {
    escape_to_root_cgroups(pid);
    let Some(dir) = ensure_container_cgroup(container_id)? else {
        return Ok(None);
    };
    let procs = dir.join("cgroup.procs");
    fs::write(&procs, format!("{pid}\n"))
        .map_err(|e| SysError::path_io("write cgroup.procs", &procs, e))?;
    Ok(Some(dir))
}

/// Enables available cgroup v2 subtree controllers and delegates `cgroup_dir` ownership
/// to `(uid_base, uid_base)` so `systemd` inside `USER_NS` can manage child slices/units.
pub fn delegate_cgroup_to_userns(cgroup_dir: &Path, uid_base: u32) -> SysResult<()> {
    if let Some(parent) = cgroup_dir.parent() {
        enable_available_controllers(parent);
    }
    enable_available_controllers(cgroup_dir);

    chown_path(cgroup_dir, uid_base, uid_base)?;
    for file in DELEGATED_CGROUP_FILES {
        let p = cgroup_dir.join(file);
        if p.exists() {
            let _ = chown_path(&p, uid_base, uid_base);
        }
    }
    if let Ok(entries) = fs::read_dir(cgroup_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s.starts_with("cpu.")
                || s.starts_with("memory.")
                || s.starts_with("pids.")
                || s.starts_with("io.")
            {
                let _ = chown_path(&entry.path(), uid_base, uid_base);
            }
        }
    }
    Ok(())
}

/// Parses newline-separated PIDs from a `cgroup.procs` buffer.
#[must_use]
pub fn parse_cgroup_procs(content: &str) -> Vec<u32> {
    let mut pids = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if let Ok(pid) = trimmed.parse::<u32>()
            && pid > 0
        {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// Recursively reads all PIDs belonging to `cgroup_dir` and any nested `systemd` child cgroups.
#[must_use]
pub fn read_cgroup_procs(cgroup_dir: &Path) -> Vec<u32> {
    let mut found = BTreeSet::new();
    let mut stack = vec![cgroup_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(raw) = fs::read_to_string(dir.join("cgroup.procs")) {
            for pid in parse_cgroup_procs(&raw) {
                found.insert(pid);
            }
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                }
            }
        }
    }
    found.into_iter().collect()
}

/// Parses `populated <0|1>` from a cgroup v2 `cgroup.events` buffer.
#[must_use]
pub fn parse_cgroup_events_populated(content: &str) -> Option<bool> {
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() == Some("populated")
            && let Some(val) = parts.next()
        {
            return match val {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            };
        }
    }
    None
}

/// Reads `cgroup.events` in `cgroup_dir` and returns `Some(false)` when `populated 0`.
#[must_use]
pub fn read_cgroup_populated(cgroup_dir: &Path) -> Option<bool> {
    let raw = fs::read_to_string(cgroup_dir.join("cgroup.events")).ok()?;
    parse_cgroup_events_populated(&raw)
}

/// Triggers kernel cgroup v2 `cgroup.kill` (available on Linux 5.14+ / Android 16 GKI).
/// Returns `true` if the file existed and the write succeeded.
#[must_use]
pub fn kill_cgroup(cgroup_dir: &Path) -> bool {
    let kill_file = cgroup_dir.join("cgroup.kill");
    if !kill_file.exists() {
        return false;
    }
    fs::write(&kill_file, "1\n").is_ok()
}

/// Recursively removes `cgroup_dir` and any nested child cgroup directories bottom-up.
pub fn remove_container_cgroup(cgroup_dir: &Path) {
    if !cgroup_dir.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(cgroup_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                remove_container_cgroup(&path);
            }
        }
    }
    let _ = fs::remove_dir(cgroup_dir);
}

/// Returns whether the calling process currently resides inside a Strata container cgroup.
#[must_use]
pub fn current_process_in_strata_cgroup() -> bool {
    match fs::read_to_string("/proc/self/cgroup") {
        Ok(raw) => raw.contains(&format!("/{CGROUP_V2_NAMESPACE}/")),
        Err(_) => false,
    }
}

/// Writes `/proc/<pid>/oom_score_adj` for a container init process.
pub fn write_oom_score_adj(pid: u32, score: i32) -> SysResult<()> {
    if !(-1000..=1000).contains(&score) {
        return Err(SysError::InvalidArgument {
            op: "write_oom_score_adj",
            detail: format!("oom_score_adj {score} out of bounds -1000..=1000"),
        });
    }
    let path = format!("/proc/{pid}/oom_score_adj");
    fs::write(&path, format!("{score}\n"))
        .map_err(|e| SysError::path_io("write oom_score_adj", path, e))
}

fn enable_available_controllers(dir: &Path) {
    let Ok(controllers) = fs::read_to_string(dir.join("cgroup.controllers")) else {
        return;
    };
    let mut enable = String::new();
    for ctrl in controllers.split_whitespace() {
        if matches!(ctrl, "cpu" | "memory" | "io" | "pids") {
            if !enable.is_empty() {
                enable.push(' ');
            }
            enable.push('+');
            enable.push_str(ctrl);
        }
    }
    if !enable.is_empty() {
        let _ = fs::write(dir.join("cgroup.subtree_control"), format!("{enable}\n"));
    }
}

fn chown_path(path: &Path, uid: u32, gid: u32) -> SysResult<()> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| SysError::InvalidCString(path.to_string_lossy().into_owned()))?;
    // SAFETY: `c_path` is a valid NUL-terminated path string.
    let rc = unsafe { libc::chown(c_path.as_ptr(), uid as libc::uid_t, gid as libc::gid_t) };
    if rc < 0 {
        return Err(SysError::path_os("chown", path));
    }
    Ok(())
}

#[cfg(test)]
#[path = "cgroup/tests.rs"]
mod tests;
