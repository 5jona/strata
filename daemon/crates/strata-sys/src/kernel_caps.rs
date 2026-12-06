//! Live Linux/Android kernel container capability probing for `daemon.capabilities`.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use flate2::read::GzDecoder;
use strata_protocol::rpc::KernelCapabilitiesResult;

const SYS_OPEN_TREE: libc::c_long = 428;
const SYS_MOVE_MOUNT: libc::c_long = 429;
const SYS_MOUNT_SETATTR: libc::c_long = 442;

/// Probes the running host kernel for container-relevant namespaces, filesystems, and syscalls.
#[must_use]
pub fn probe_kernel_capabilities() -> KernelCapabilitiesResult {
    let kernel_release = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| "unknown".to_owned());

    let filesystems = fs::read_to_string("/proc/filesystems")
        .map(|s| parse_proc_filesystems(&s))
        .unwrap_or_default();
    let cgroups = fs::read_to_string("/proc/cgroups")
        .map(|s| parse_proc_cgroups(&s))
        .unwrap_or_default();
    let kcfg = read_proc_config_gz().unwrap_or_default();

    let pid_ns =
        kcfg.contains("CONFIG_PID_NS") || Path::new("/proc/self/ns/pid_for_children").exists();
    let ipc_ns = kcfg.contains("CONFIG_IPC_NS") || Path::new("/proc/self/ns/ipc").exists();
    let sysv_ipc = kcfg.contains("CONFIG_SYSVIPC")
        || Path::new("/proc/sysvipc/shm").exists()
        || Path::new("/proc/sys/kernel/shmmax").exists();
    let user_ns = kcfg.contains("CONFIG_USER_NS") || Path::new("/proc/self/ns/user").exists();
    let net_ns = kcfg.contains("CONFIG_NET_NS") || Path::new("/proc/self/ns/net").exists();
    let overlay_fs = kcfg.contains("CONFIG_OVERLAY_FS") || filesystems.contains("overlay");
    let fuse_fs = kcfg.contains("CONFIG_FUSE_FS") || filesystems.contains("fuse");
    let cgroup_v2 =
        filesystems.contains("cgroup2") || Path::new("/sys/fs/cgroup/cgroup.controllers").exists();
    let cgroup_pids = kcfg.contains("CONFIG_CGROUP_PIDS")
        || cgroups.contains("pids")
        || read_cgroup2_controllers().contains("pids");
    let cgroup_bpf = kcfg.contains("CONFIG_CGROUP_BPF") || Path::new("/sys/fs/bpf").exists();
    let io_uring = kcfg.contains("CONFIG_IO_URING") || probe_io_uring_syscall();
    let kvm = kcfg.contains("CONFIG_KVM") || Path::new("/dev/kvm").exists();
    let devtmpfs = kcfg.contains("CONFIG_DEVTMPFS") || filesystems.contains("devtmpfs");
    let idmapped_mounts = user_ns && probe_idmapped_mount_syscalls();
    let tmpfs_xattr = kcfg.contains("CONFIG_TMPFS_XATTR") || probe_tmpfs_xattr();
    let posix_mqueue = kcfg.contains("CONFIG_POSIX_MQUEUE")
        || filesystems.contains("mqueue")
        || Path::new("/proc/sys/fs/mqueue").exists();

    let kallsyms = fs::read_to_string("/proc/kallsyms").ok();
    let modules = fs::read_to_string("/proc/modules").ok();
    let container_exemption_present =
        detect_container_exemption(kallsyms.as_deref(), modules.as_deref());

    let systemd_ready = pid_ns && user_ns && cgroup_v2;
    let (_, docker_ready) = compute_readiness(pid_ns, ipc_ns, net_ns, overlay_fs, cgroup_v2);

    KernelCapabilitiesResult {
        kernel_release,
        pid_ns,
        ipc_ns,
        sysv_ipc,
        user_ns,
        net_ns,
        overlay_fs,
        fuse_fs,
        cgroup_v2,
        cgroup_pids,
        cgroup_bpf,
        io_uring,
        kvm,
        devtmpfs,
        idmapped_mounts,
        tmpfs_xattr,
        posix_mqueue,
        container_exemption_present,
        systemd_ready,
        docker_ready,
    }
}

/// Computes derived high-level container readiness flags (`systemd_ready`, `docker_ready`).
#[must_use]
pub fn compute_readiness(
    pid_ns: bool,
    ipc_ns: bool,
    net_ns: bool,
    overlay_fs: bool,
    cgroup_v2: bool,
) -> (bool, bool) {
    let systemd_ready = pid_ns && cgroup_v2;
    let docker_ready = pid_ns && ipc_ns && net_ns && overlay_fs && cgroup_v2;
    (systemd_ready, docker_ready)
}

/// Determines whether container-scoped OEM security hook exemption is active or unnecessary.
#[must_use]
pub fn detect_container_exemption(kallsyms: Option<&str>, modules: Option<&str>) -> bool {
    if let Some(syms) = kallsyms
        && syms.contains("strata_is_container_task")
    {
        return true;
    }
    if let Some(mods) = modules {
        let has_oem_guard = mods.lines().any(|line| {
            let mod_name = line.split_whitespace().next().unwrap_or("");
            mod_name.starts_with("oplus_secure_guard")
                || mod_name.starts_with("secure_guard")
                || mod_name.starts_with("rootguard")
        });
        return !has_oem_guard;
    }
    false
}

/// Parses filesystem names from `/proc/filesystems`.
#[must_use]
pub fn parse_proc_filesystems(raw: &str) -> BTreeSet<String> {
    raw.lines()
        .filter_map(|line| line.split_whitespace().last())
        .map(ToOwned::to_owned)
        .collect()
}

/// Parses enabled cgroup subsystem names from `/proc/cgroups`.
#[must_use]
pub fn parse_proc_cgroups(raw: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 4 && parts[3] == "1" {
            out.insert(parts[0].to_owned());
        }
    }
    out
}

/// Parses enabled `CONFIG_*=y` / `CONFIG_*=m` keys from uncompressed kernel config text.
#[must_use]
pub fn parse_kernel_config_text(raw: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some((key, val)) = trimmed.split_once('=')
            && key.starts_with("CONFIG_")
            && (val == "y" || val == "m")
        {
            out.insert(key.to_owned());
        }
    }
    out
}

fn read_cgroup2_controllers() -> BTreeSet<String> {
    fs::read_to_string("/sys/fs/cgroup/cgroup.controllers")
        .map(|s| s.split_whitespace().map(ToOwned::to_owned).collect())
        .unwrap_or_default()
}

fn read_proc_config_gz() -> Option<BTreeSet<String>> {
    let file = File::open("/proc/config.gz").ok()?;
    let mut decoder = GzDecoder::new(file);
    let mut text = String::new();
    decoder.read_to_string(&mut text).ok()?;
    Some(parse_kernel_config_text(&text))
}

fn probe_io_uring_syscall() -> bool {
    // SAFETY: Passing 0 entries and NULL params never allocates; returns EFAULT/EINVAL if supported,
    // or ENOSYS when CONFIG_IO_URING is disabled.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_io_uring_setup,
            0 as libc::c_uint,
            std::ptr::null_mut::<libc::c_void>(),
        )
    };
    if rc >= 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOSYS)
}

fn probe_idmapped_mount_syscalls() -> bool {
    let Ok(empty) = CString::new("") else {
        return false;
    };
    let check_not_enosys = |rc: libc::c_long| -> bool {
        rc >= 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOSYS)
    };
    // SAFETY: Invalid negative fds and empty flags test syscall presence without modifying mounts.
    let open_tree_ok =
        check_not_enosys(unsafe { libc::syscall(SYS_OPEN_TREE, -1_i32, empty.as_ptr(), 0_u32) });
    // SAFETY: Invalid negative fd with zero size probes `mount_setattr` syscall availability.
    let setattr_ok = check_not_enosys(unsafe {
        libc::syscall(
            SYS_MOUNT_SETATTR,
            -1_i32,
            empty.as_ptr(),
            0_u32,
            std::ptr::null::<libc::c_void>(),
            0_usize,
        )
    });
    // SAFETY: Invalid negative fd probes `move_mount` syscall availability.
    let move_mount_ok = check_not_enosys(unsafe {
        libc::syscall(
            SYS_MOVE_MOUNT,
            -1_i32,
            empty.as_ptr(),
            -1_i32,
            empty.as_ptr(),
            0_u32,
        )
    });
    open_tree_ok && setattr_ok && move_mount_ok
}

fn probe_tmpfs_xattr() -> bool {
    let Ok(path) = CString::new("/dev/shm") else {
        return false;
    };
    let Ok(attr) = CString::new("security.capability") else {
        return false;
    };
    // SAFETY: `path` and `attr` are valid NUL-terminated strings; size 0 queries attribute existence.
    let rc = unsafe { libc::getxattr(path.as_ptr(), attr.as_ptr(), std::ptr::null_mut(), 0) };
    if rc >= 0 {
        return true;
    }
    matches!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ENODATA | libc::ERANGE)
    )
}

#[cfg(test)]
#[path = "kernel_caps/tests.rs"]
mod tests;
