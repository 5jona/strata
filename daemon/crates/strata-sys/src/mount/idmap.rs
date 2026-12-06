//! Linux ID-mapped mount helpers (`open_tree` + `mount_setattr(MOUNT_ATTR_IDMAP)` + `move_mount`).

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;

use crate::error::{SysError, SysResult};
use crate::mount::os_to_cstring;

const SYS_OPEN_TREE: libc::c_long = 428;
const SYS_MOVE_MOUNT: libc::c_long = 429;
const SYS_MOUNT_SETATTR: libc::c_long = 442;

const OPEN_TREE_CLONE: libc::c_uint = 1;
const OPEN_TREE_CLOEXEC: libc::c_uint = libc::O_CLOEXEC as libc::c_uint;
const AT_EMPTY_PATH: libc::c_int = 0x1000;
const MOUNT_ATTR_IDMAP: u64 = 0x0010_0000;
const MOVE_MOUNT_F_EMPTY_PATH: libc::c_uint = 0x0000_0004;

#[repr(C)]
struct MountAttr {
    attr_set: u64,
    attr_clr: u64,
    propagation: u64,
    userns_fd: u64,
}

/// Clones `source_mnt` via `open_tree(OPEN_TREE_CLONE)`, applies `MOUNT_ATTR_IDMAP` bound to
/// `userns_fd` via `mount_setattr`, and attaches it at `target_mnt` via `move_mount`.
///
/// Fails explicitly if the kernel or backing filesystem does not support `FS_ALLOW_IDMAP`.
pub fn mount_idmapped_tree(
    source_mnt: &Path,
    target_mnt: &Path,
    userns_fd: RawFd,
) -> SysResult<()> {
    if userns_fd < 0 {
        return Err(SysError::InvalidArgument {
            op: "mount_idmapped_tree",
            detail: "userns_fd must be a valid open file descriptor".to_owned(),
        });
    }
    let c_source = os_to_cstring(source_mnt.as_os_str())?;
    let c_target = os_to_cstring(target_mnt.as_os_str())?;
    let empty = CString::new("").map_err(|_| SysError::InvalidCString(String::new()))?;

    // SAFETY: `c_source` is NUL-terminated and `OPEN_TREE_CLONE | OPEN_TREE_CLOEXEC` creates a detached mount fd.
    let raw_tree = unsafe {
        libc::syscall(
            SYS_OPEN_TREE,
            libc::AT_FDCWD,
            c_source.as_ptr(),
            OPEN_TREE_CLONE | OPEN_TREE_CLOEXEC,
        )
    };
    if raw_tree < 0 {
        return Err(SysError::path_os("open_tree(OPEN_TREE_CLONE)", source_mnt));
    }
    // SAFETY: `raw_tree` is a newly allocated valid detached mount fd.
    let tree_fd = unsafe { OwnedFd::from_raw_fd(raw_tree as RawFd) };

    let attr = MountAttr {
        attr_set: MOUNT_ATTR_IDMAP,
        attr_clr: 0,
        propagation: 0,
        userns_fd: userns_fd as u64,
    };
    // SAFETY: `tree_fd` is open, `empty` is NUL-terminated, and `attr` matches kernel `struct mount_attr`.
    let set_rc = unsafe {
        libc::syscall(
            SYS_MOUNT_SETATTR,
            tree_fd.as_raw_fd(),
            empty.as_ptr(),
            AT_EMPTY_PATH,
            &attr as *const MountAttr,
            std::mem::size_of::<MountAttr>(),
        )
    };
    if set_rc < 0 {
        let err = io::Error::last_os_error();
        if matches!(
            err.raw_os_error(),
            Some(libc::EINVAL | libc::EOPNOTSUPP | libc::ENOSYS)
        ) {
            return Err(SysError::InvalidArgument {
                op: "mount_setattr(MOUNT_ATTR_IDMAP)",
                detail: format!(
                    "backing filesystem at '{}' does not support FS_ALLOW_IDMAP ({err})",
                    source_mnt.display()
                ),
            });
        }
        return Err(SysError::path_io(
            "mount_setattr(MOUNT_ATTR_IDMAP)",
            source_mnt,
            err,
        ));
    }

    // SAFETY: `tree_fd` is a valid detached mount fd and `c_target` is NUL-terminated.
    let move_rc = unsafe {
        libc::syscall(
            SYS_MOVE_MOUNT,
            tree_fd.as_raw_fd(),
            empty.as_ptr(),
            libc::AT_FDCWD,
            c_target.as_ptr(),
            MOVE_MOUNT_F_EMPTY_PATH,
        )
    };
    if move_rc < 0 {
        return Err(SysError::path_os("move_mount", target_mnt));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_attr_matches_linux_uapi_size_and_rejects_bad_fd() {
        assert_eq!(std::mem::size_of::<MountAttr>(), 32);
        let err = mount_idmapped_tree(Path::new("/tmp"), Path::new("/tmp"), -1)
            .expect_err("negative userns_fd must be rejected");
        assert!(matches!(err, SysError::InvalidArgument { .. }));
    }
}
