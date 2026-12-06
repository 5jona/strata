//! Container `tmpfs /dev` assembly (`init_user_ns`), container-owned `devpts` (`user_ns`),
//! and explicit `host_runtime` / `Debug` mode bind mounts.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, symlink};
use std::path::Path;

use crate::error::{SysError, SysResult};
use crate::mount;

struct UmaskGuard {
    prev: libc::mode_t,
}

impl UmaskGuard {
    fn zero() -> Self {
        // SAFETY: `umask(0)` is always safe in single-threaded stage-2 setup and restored on drop.
        let prev = unsafe { libc::umask(0) };
        Self { prev }
    }
}

impl Drop for UmaskGuard {
    fn drop(&mut self) {
        // SAFETY: Restores the process umask saved in `UmaskGuard::zero`.
        unsafe {
            libc::umask(self.prev);
        }
    }
}

/// Core safe character device nodes created inside container `tmpfs /dev`.
/// `/dev/ptmx` is symlinked to `pts/ptmx` so container PTYs use the container-owned `devpts`.
const SAFE_CHAR_DEVS: &[(&str, u32, u32, u32)] = &[
    ("null", 1, 3, 0o666),
    ("zero", 1, 5, 0o666),
    ("full", 1, 7, 0o666),
    ("random", 1, 8, 0o666),
    ("urandom", 1, 9, 0o666),
    ("tty", 5, 0, 0o666),
];

/// Standard `/dev` symlinks pointing to `/proc/self/fd` and `pts/ptmx`.
const DEV_SYMLINKS: &[(&str, &str)] = &[
    ("fd", "/proc/self/fd"),
    ("stdin", "/proc/self/fd/0"),
    ("stdout", "/proc/self/fd/1"),
    ("stderr", "/proc/self/fd/2"),
    ("ptmx", "pts/ptmx"),
];

/// Assembles `<rootfs>/dev` in `init_user_ns` (inside Stage-2 helper `mnt_ns`) before entering `user_ns`:
/// mounts `tmpfs` owned by `uid_base`, creates standard char devs + `extra_char_devs` chowned to
/// `uid_base`, creates `pts`/`shm`/`mqueue` dirs, symlinks `ptmx -> pts/ptmx`, and mounts `dev/shm`.
pub fn setup_userns_dev_tree(
    rootfs: &Path,
    uid_base: u32,
    extra_char_devs: &[String],
) -> SysResult<()> {
    let dev_dir = rootfs.join("dev");
    ensure_dir(&dev_dir)?;

    let dev_opts = format!("mode=0755,size=16m,uid={uid_base},gid={uid_base}");
    // Minimal tmpfs /dev (must NOT pass MS_NODEV so created character devices remain usable).
    mount::mount(
        Some(Path::new("tmpfs")),
        &dev_dir,
        Some("tmpfs"),
        libc::MS_NOSUID,
        Some(&dev_opts),
    )?;

    {
        let _umask = UmaskGuard::zero();
        for &(name, major, minor, mode) in SAFE_CHAR_DEVS {
            let dev_path = dev_dir.join(name);
            let rdev = libc::makedev(major, minor);
            mknod_char(&dev_path, mode, rdev)?;
            chown_node(&dev_path, uid_base, uid_base)?;
        }

        for &(link_name, target) in DEV_SYMLINKS {
            let link_path = dev_dir.join(link_name);
            let _ = fs::remove_file(&link_path);
            symlink(target, &link_path).map_err(|e| SysError::path_io("symlink", &link_path, e))?;
        }

        for sub in ["pts", "shm", "mqueue"] {
            let sub_dir = dev_dir.join(sub);
            ensure_dir(&sub_dir)?;
            chown_node(&sub_dir, uid_base, uid_base)?;
        }

        for extra in extra_char_devs {
            if !expose_host_char_dev_owned(&dev_dir, extra, uid_base)? {
                eprintln!("strata: optional host char dev '/dev/{extra}' not found, skipping");
            }
        }
    }

    let shm_dir = dev_dir.join("shm");
    let shm_opts = format!("mode=1777,uid={uid_base},gid={uid_base}");
    mount::mount(
        Some(Path::new("tmpfs")),
        &shm_dir,
        Some("tmpfs"),
        libc::MS_NOSUID | libc::MS_NODEV,
        Some(&shm_opts),
    )?;
    Ok(())
}

/// Mounts a container-owned `devpts` (`newinstance,ptmxmode=0666,mode=0620,gid=5`) on `pts_dir`.
/// Must be called **inside** `container_user_ns` + `mnt_ns` so `s_user_ns == container_user_ns`
/// and `ttyname()` / `/dev/ptmx` PTY allocation work natively.
pub fn mount_container_devpts(pts_dir: &Path) -> SysResult<()> {
    ensure_dir(pts_dir)?;
    mount::mount(
        Some(Path::new("devpts")),
        pts_dir,
        Some("devpts"),
        libc::MS_NOSUID | libc::MS_NOEXEC,
        Some("newinstance,ptmxmode=0666,mode=0620,gid=5"),
    )
}

/// Sets up explicit full host-runtime mode (`debug` or `hostRuntime=true`), bind-mounting
/// host `/proc`, `/sys`, and `/dev` recursively while ensuring writable `mode=1777` `/dev/shm`.
pub fn setup_host_runtime_virtual_fs(rootfs: &Path) -> SysResult<()> {
    for name in ["proc", "sys", "dev"] {
        let host = Path::new("/").join(name);
        let dst = rootfs.join(name);
        ensure_dir(&dst)?;
        mount::mount(Some(&host), &dst, None, libc::MS_BIND | libc::MS_REC, None)?;
    }

    let shm_dir = rootfs.join("dev/shm");
    ensure_dir(&shm_dir)?;
    let _ = mount::mount(
        Some(Path::new("tmpfs")),
        &shm_dir,
        Some("tmpfs"),
        libc::MS_NOSUID | libc::MS_NODEV,
        Some("mode=1777"),
    );
    Ok(())
}

/// Exposes a host character device node inside `container_dev_dir` owned by `uid_base:uid_base`.
///
/// Returns `Ok(true)` when created, `Ok(false)` when the host node does not exist
/// (`ErrorKind::NotFound`), and `Err` on non-character-device targets or real syscall failures.
pub fn expose_host_char_dev_owned(
    container_dev_dir: &Path,
    relative_name: &str,
    uid_base: u32,
) -> SysResult<bool> {
    expose_char_dev_from_root(
        Path::new("/dev"),
        container_dev_dir,
        relative_name,
        Some(uid_base),
    )
}

fn expose_char_dev_from_root(
    host_dev_root: &Path,
    container_dev_dir: &Path,
    relative_name: &str,
    uid_base: Option<u32>,
) -> SysResult<bool> {
    let host_dev = host_dev_root.join(relative_name);
    let meta = match fs::metadata(&host_dev) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(SysError::path_io("stat char dev", &host_dev, e)),
    };
    if !meta.file_type().is_char_device() {
        return Err(SysError::InvalidArgument {
            op: "expose_host_char_dev",
            detail: format!("'{}' is not a character device", host_dev.display()),
        });
    }
    let dst = container_dev_dir.join(relative_name);
    if let Some(parent) = dst.parent() {
        ensure_dir(parent)?;
        if let Some(uid) = uid_base {
            let _ = chown_node(parent, uid, uid);
        }
    }
    let perms = meta.mode() & 0o666;
    mknod_char(&dst, if perms == 0 { 0o660 } else { perms }, meta.rdev())?;
    if let Some(uid) = uid_base {
        chown_node(&dst, uid, uid)?;
    }
    Ok(true)
}

fn mknod_char(path: &Path, perms: u32, rdev: libc::dev_t) -> SysResult<()> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| SysError::InvalidCString(path.to_string_lossy().into_owned()))?;
    let mode = (libc::S_IFCHR | (perms as libc::mode_t)) as libc::mode_t;
    // SAFETY: `c_path` is a valid NUL-terminated path and `mode` specifies `S_IFCHR`.
    let rc = unsafe { libc::mknod(c_path.as_ptr(), mode, rdev) };
    if rc < 0 {
        return Err(SysError::path_os("mknod", path));
    }
    Ok(())
}

fn chown_node(path: &Path, uid: u32, gid: u32) -> SysResult<()> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| SysError::InvalidCString(path.to_string_lossy().into_owned()))?;
    // SAFETY: `c_path` is a valid NUL-terminated path string.
    let rc = unsafe { libc::chown(c_path.as_ptr(), uid as libc::uid_t, gid as libc::gid_t) };
    if rc < 0 {
        return Err(SysError::path_os("chown", path));
    }
    Ok(())
}

fn ensure_dir(path: &Path) -> SysResult<()> {
    if path.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(path).map_err(|e| SysError::path_io("mkdir", path, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_char_dev_skips_missing_and_rejects_regular_files() {
        let base = std::env::temp_dir().join(format!("strata-devfs-test-{}", std::process::id()));
        let host_root = base.join("host_dev");
        let dst_root = base.join("dst_dev");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&host_root).expect("create host_dev");
        fs::create_dir_all(&dst_root).expect("create dst_dev");

        let missing = expose_char_dev_from_root(&host_root, &dst_root, "uinput", None)
            .expect("missing optional dev should return Ok(false)");
        assert!(!missing);

        let reg_file = host_root.join("not_a_chardev");
        fs::write(&reg_file, b"plain").expect("write regular file");
        let err = expose_char_dev_from_root(&host_root, &dst_root, "not_a_chardev", None);
        assert!(matches!(
            err,
            Err(SysError::InvalidArgument {
                op: "expose_host_char_dev",
                ..
            })
        ));

        let _ = fs::remove_dir_all(&base);
    }
}
