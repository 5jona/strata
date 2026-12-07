//! Stage-2 Phase 1 host `init_user_ns` mount assembly, `USER_NS` creation, and cgroup delegation.

use std::fs;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::symlink;
use std::path::Path;

use strata_protocol::constants::container_bridge_host_dir;
use strata_sys::{cgroup, devfs, mount, namespace, procfs};

use crate::error::{RuntimeError, RuntimeResult};
use crate::fs_atomic::ensure_dir_mode;
use crate::stage2::Stage2Spec;

/// Creates an isolated `USER_NS` via a short-lived helper child, writes `uid_map`/`gid_map`,
/// opens `/proc/<helper>/ns/user`, and reaps the helper cleanly.
pub(super) fn create_userns_fd(uid_base: u32, uid_count: u32) -> RuntimeResult<OwnedFd> {
    let (ready_r, ready_w) = create_pipe()?;
    let (done_r, done_w) = create_pipe()?;

    match namespace::fork_process().map_err(RuntimeError::from_sys)? {
        None => {
            drop(ready_r);
            drop(done_w);
            if namespace::unshare_user_namespace().is_err() {
                // SAFETY: Child exits immediately on `unshare(CLONE_NEWUSER)` failure.
                unsafe { libc::_exit(1) };
            }
            let mut w = fs::File::from(ready_w);
            let _ = w.write_all(&[1]);
            drop(w);

            let mut r = fs::File::from(done_r);
            let mut buf = [0_u8; 1];
            let _ = r.read(&mut buf);
            // SAFETY: Helper exits cleanly once parent captured `/proc/<pid>/ns/user`.
            unsafe { libc::_exit(0) };
        }
        Some(helper_pid) => {
            drop(ready_w);
            drop(done_r);

            let mut r = fs::File::from(ready_r);
            let mut ready_byte = [0_u8; 1];
            let n = r.read(&mut ready_byte).unwrap_or(0);
            if n == 0 || ready_byte[0] != 1 {
                let _ = namespace::waitpid_status(helper_pid);
                return Err(RuntimeError::InvalidArgument(
                    "kernel lacks CONFIG_USER_NS support (unshare CLONE_NEWUSER failed); use a USER_NS-enabled kernel or enable hostRuntime (lightweight fallback)".to_owned(),
                ));
            }

            if let Err(err) = namespace::userns_write_maps(helper_pid, uid_base, uid_count) {
                drop(done_w);
                let _ = namespace::waitpid_status(helper_pid);
                return Err(RuntimeError::from_sys(err));
            }

            let ns_path = format!("/proc/{helper_pid}/ns/user");
            let userns_file = fs::File::open(&ns_path).map_err(|source| RuntimeError::Io {
                op: "open helper userns fd",
                source,
            });
            drop(done_w);
            let _ = namespace::waitpid_status(helper_pid);

            let file = userns_file?;
            Ok(OwnedFd::from(file))
        }
    }
}

/// Delegates `/sys/fs/cgroup/strata/<id>` to `uid_base` when running in `USER_NS`.
pub(super) fn setup_container_cgroup(spec: &Stage2Spec) {
    let Ok(Some(cgroup_dir)) =
        cgroup::attach_pid_to_container_cgroup(&spec.container_id, std::process::id())
    else {
        return;
    };
    if !spec.host_runtime {
        let _ = cgroup::delegate_cgroup_to_userns(&cgroup_dir, spec.uid_map_start);
    }
    if let Some(score) = spec.oom_score_adj {
        let _ = cgroup::write_oom_score_adj(std::process::id(), score);
    }
}

/// Phase 1: Assembles the container mount tree inside a private `init_user_ns` mount namespace
/// using `MOUNT_ATTR_IDMAP`, `tmpfs /dev`, `/run`, `/tmp`, bridge dir, and configured bind mounts.
pub(super) fn assemble_userns_mount_tree(
    spec: &Stage2Spec,
    mount_dir: &Path,
    userns_fd: &OwnedFd,
) -> RuntimeResult<()> {
    // SAFETY: Single-threaded stage-2 helper creates a private mount namespace before mounting.
    let rc = unsafe { libc::unshare(libc::CLONE_NEWNS) };
    if rc < 0 {
        return Err(RuntimeError::Io {
            op: "unshare(CLONE_NEWNS helper)",
            source: std::io::Error::last_os_error(),
        });
    }
    mount::make_rprivate(Path::new("/")).map_err(RuntimeError::from_sys)?;

    // Pre-create all rootfs mountpoints on the un-idmapped ext4 tree while host UID 0 has
    // direct VFS access; creating entries after `MOUNT_ATTR_IDMAP` fails with `EOVERFLOW`.
    prepare_rootfs_mountpoints(spec, mount_dir)?;

    // Clone & idmap `mount_dir` onto itself inside the private helper mount namespace.
    mount::mount_idmapped_tree(mount_dir, mount_dir, userns_fd.as_raw_fd())
        .map_err(RuntimeError::from_sys)?;

    devfs::setup_userns_dev_tree(mount_dir, spec.uid_map_start, &spec.extra_char_devs)
        .map_err(RuntimeError::from_sys)?;

    let uid = spec.uid_map_start;
    let run_dir = mount_dir.join("run");
    mount::mount(
        Some(Path::new("tmpfs")),
        &run_dir,
        Some("tmpfs"),
        libc::MS_NOSUID | libc::MS_NODEV,
        Some(&format!("mode=0755,size=64m,uid={uid},gid={uid}")),
    )
    .map_err(RuntimeError::from_sys)?;

    let tmp_dir = mount_dir.join("tmp");
    mount::mount(
        Some(Path::new("tmpfs")),
        &tmp_dir,
        Some("tmpfs"),
        libc::MS_NOSUID | libc::MS_NODEV,
        Some(&format!("mode=1777,size=256m,uid={uid},gid={uid}")),
    )
    .map_err(RuntimeError::from_sys)?;

    let run_strata = run_dir.join("strata");
    ensure_dir_mode(&run_strata, 0o755)?;
    chown_path(&run_strata, uid, uid)?;

    let host_env_link = run_strata.join("host.env");
    let _ = fs::remove_file(&host_env_link);
    symlink("/etc/strata/host.env", &host_env_link).map_err(|source| RuntimeError::Io {
        op: "symlink /run/strata/host.env",
        source,
    })?;

    if spec.host_bridge {
        let host_bridge_dir = container_bridge_host_dir(&spec.container_id);
        let host_bridge_path = Path::new(&host_bridge_dir);
        ensure_dir_mode(host_bridge_path, 0o755)?;
        let container_bridge = run_strata.join("bridge");
        ensure_dir_mode(&container_bridge, 0o755)?;
        chown_path(&container_bridge, uid, uid)?;
        bind_mount_into(host_bridge_path, &container_bridge, false)?;
    }

    mount_optional_host_binds(spec, mount_dir, Some(userns_fd.as_raw_fd()))?;

    // Linux `mount_too_revealing()` requires an uncovered `proc` (and `sysfs` when isolating
    // `NET_NS`) to be visible in the mount namespace before a non-init `user_ns` may mount its
    // own `PID_NS`/`NET_NS`-scoped `/proc` and `/sys`. Mount clean instances before `pivot_root`
    // so Container PID 1 can overmount them cleanly inside `container_user_ns`.
    mount::mount(
        Some(Path::new("proc")),
        &mount_dir.join("proc"),
        Some("proc"),
        libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
        None,
    )
    .map_err(RuntimeError::from_sys)?;
    let isolate_net = !spec.host_runtime;
    if isolate_net {
        mount::mount(
            Some(Path::new("sysfs")),
            &mount_dir.join("sys"),
            Some("sysfs"),
            libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
            None,
        )
        .map_err(RuntimeError::from_sys)?;
    }

    // Perform `pivot_root` while still in `init_user_ns` so `mount_dir` is not `MNT_LOCKED`
    // (Linux `do_sys_pivot_root` rejects `IS_MNT_LOCKED(new_mnt)` with `EINVAL` after an
    // unprivileged `user_ns` clones a parent `mnt_ns`).
    std::env::set_current_dir(mount_dir).map_err(|source| RuntimeError::Io {
        op: "chdir(mount_dir)",
        source,
    })?;
    mount::pivot_root_in_place().map_err(RuntimeError::from_sys)
}

fn prepare_rootfs_mountpoints(spec: &Stage2Spec, mount_dir: &Path) -> RuntimeResult<()> {
    for (rel, mode) in [
        ("dev", 0o755),
        ("proc", 0o555),
        ("sys", 0o555),
        ("run", 0o755),
        ("tmp", 0o1777),
    ] {
        let dir = mount_dir.join(rel);
        if !dir.is_dir() {
            ensure_dir_mode(&dir, mode)?;
        }
    }
    if spec.bind_data_local_tmp && Path::new("/data/local/tmp").is_dir() {
        prepare_bind_target(
            Path::new("/data/local/tmp"),
            &mount_dir.join("data/local/tmp"),
        )?;
    }
    for bm in &spec.extra_mounts {
        let host_path = Path::new(&bm.host_path);
        if !host_path.exists()
            || bm.container_path == "/sys"
            || bm.container_path.starts_with("/sys/")
        {
            continue;
        }
        let target_path = mount_dir.join(bm.container_path.trim_start_matches('/'));
        prepare_bind_target(host_path, &target_path)?;
    }
    Ok(())
}

/// Applies `/data/local/tmp` and configured `extra_mounts` into `mount_dir`.
pub(super) fn mount_optional_host_binds(
    spec: &Stage2Spec,
    mount_dir: &Path,
    userns_fd: Option<i32>,
) -> RuntimeResult<()> {
    if spec.bind_data_local_tmp && Path::new("/data/local/tmp").is_dir() {
        let target = mount_dir.join("data/local/tmp");
        bind_with_optional_idmap(Path::new("/data/local/tmp"), &target, false, userns_fd)?;
    }

    for bm in &spec.extra_mounts {
        let host_path = Path::new(&bm.host_path);
        if !host_path.exists() {
            eprintln!(
                "strata stage2: skipping extra mount '{}': host path does not exist",
                bm.host_path
            );
            continue;
        }
        let rel = bm.container_path.trim_start_matches('/');
        let target_path = mount_dir.join(rel);
        let is_sysfs_target = bm.container_path == "/sys" || bm.container_path.starts_with("/sys/");
        if is_sysfs_target && !target_path.exists() {
            eprintln!(
                "strata stage2: skipping extra mount '{}' -> '{}': sysfs mountpoint does not exist",
                bm.host_path, bm.container_path
            );
            continue;
        }
        if let Err(err) = bind_with_optional_idmap(host_path, &target_path, bm.read_only, userns_fd)
        {
            if is_sysfs_target {
                eprintln!(
                    "strata stage2: skipping optional sysfs mount '{}' -> '{}': {err}",
                    bm.host_path, bm.container_path
                );
                continue;
            }
            return Err(err);
        }
    }
    Ok(())
}

fn bind_with_optional_idmap(
    host_path: &Path,
    target_path: &Path,
    read_only: bool,
    userns_fd: Option<i32>,
) -> RuntimeResult<()> {
    prepare_bind_target(host_path, target_path)?;
    if !read_only
        && let Some(ufd) = userns_fd
        && mount::mount_idmapped_tree(host_path, target_path, ufd).is_ok()
    {
        return Ok(());
    }
    bind_mount_into(host_path, target_path, read_only)
}

pub(super) fn bind_mount_into(
    host_path: &Path,
    target_path: &Path,
    read_only: bool,
) -> RuntimeResult<()> {
    bind_mount_into_opts(host_path, target_path, read_only, true)
}

fn bind_mount_into_opts(
    host_path: &Path,
    target_path: &Path,
    read_only: bool,
    recursive: bool,
) -> RuntimeResult<()> {
    prepare_bind_target(host_path, target_path)?;
    let flags = if recursive {
        libc::MS_BIND | libc::MS_REC
    } else {
        libc::MS_BIND
    };
    mount::mount(Some(host_path), target_path, None, flags, None)
        .map_err(RuntimeError::from_sys)?;

    if read_only {
        let existing_flags =
            procfs::read_mount_flags(target_path).map_err(RuntimeError::from_sys)?;
        mount::mount(
            None,
            target_path,
            None,
            existing_flags | libc::MS_BIND | libc::MS_REMOUNT | libc::MS_RDONLY,
            None,
        )
        .map_err(RuntimeError::from_sys)?;
    }
    Ok(())
}

fn prepare_bind_target(host_path: &Path, target_path: &Path) -> RuntimeResult<()> {
    if host_path.is_dir() {
        if !target_path.exists() {
            ensure_dir_mode(target_path, 0o755)?;
        }
    } else {
        if let Some(parent) = target_path.parent()
            && !parent.exists()
        {
            ensure_dir_mode(parent, 0o755)?;
        }
        if !target_path.exists() {
            let _ = fs::File::create(target_path);
        }
    }
    Ok(())
}

pub(super) fn create_pipe() -> RuntimeResult<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: `fds` is a writable 2-element array for `pipe2(O_CLOEXEC)`.
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
    if rc < 0 {
        return Err(RuntimeError::Io {
            op: "pipe2",
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: Both fds are newly allocated valid pipe descriptors.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn chown_path(path: &Path, uid: u32, gid: u32) -> RuntimeResult<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| RuntimeError::InvalidArgument(format!("invalid path '{}'", path.display())))?;
    // SAFETY: `c_path` is a valid NUL-terminated path string.
    let rc = unsafe { libc::chown(c_path.as_ptr(), uid as libc::uid_t, gid as libc::gid_t) };
    if rc < 0 {
        return Err(RuntimeError::Io {
            op: "chown",
            source: std::io::Error::last_os_error(),
        });
    }
    Ok(())
}
