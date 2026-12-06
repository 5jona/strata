//! `USER_NS` UID/GID map helpers, single-threaded `fork`/`waitpid`, `prctl` subreaper/pdeathsig, and UID/GID switching.

use std::fs;
use std::io;
use std::os::fd::RawFd;

use crate::error::{SysError, SysResult};

/// Unshares a new user namespace (`CLONE_NEWUSER`) for the calling process.
pub fn unshare_user_namespace() -> SysResult<()> {
    // SAFETY: `unshare(CLONE_NEWUSER)` is safe in a single-threaded helper process.
    let rc = unsafe { libc::unshare(libc::CLONE_NEWUSER) };
    if rc < 0 {
        return Err(SysError::last_os("unshare(CLONE_NEWUSER)"));
    }
    Ok(())
}

/// Writes `/proc/<child_pid>/uid_map`, `/proc/<child_pid>/setgroups` (`allow`), and
/// `/proc/<child_pid>/gid_map` mapping container `0..count` onto host `host_base..host_base+count`.
pub fn userns_write_maps(child_pid: u32, host_base: u32, count: u32) -> SysResult<()> {
    if child_pid == 0 {
        return Err(SysError::InvalidArgument {
            op: "userns_write_maps",
            detail: "child_pid must be > 0".to_owned(),
        });
    }
    if count == 0 || host_base.checked_add(count).is_none() {
        return Err(SysError::InvalidArgument {
            op: "userns_write_maps",
            detail: format!("invalid map range {host_base}..+{count}"),
        });
    }

    let range = format!("0 {host_base} {count}\n");
    let uid_map = format!("/proc/{child_pid}/uid_map");
    fs::write(&uid_map, &range).map_err(|e| SysError::path_io("write uid_map", uid_map, e))?;

    let setgroups = format!("/proc/{child_pid}/setgroups");
    fs::write(&setgroups, "allow\n")
        .map_err(|e| SysError::path_io("write setgroups", setgroups, e))?;

    let gid_map = format!("/proc/{child_pid}/gid_map");
    fs::write(&gid_map, &range).map_err(|e| SysError::path_io("write gid_map", gid_map, e))?;
    Ok(())
}

/// Enters an open `userns_fd` via `setns(CLONE_NEWUSER)` and resets `uid`/`gid` to container `0:0`.
pub fn enter_user_namespace(userns_fd: RawFd) -> SysResult<()> {
    // SAFETY: `userns_fd` is a valid open `/proc/<pid>/ns/user` descriptor.
    let rc = unsafe { libc::setns(userns_fd, libc::CLONE_NEWUSER) };
    if rc < 0 {
        return Err(SysError::last_os("setns(CLONE_NEWUSER)"));
    }
    // SAFETY: Setting real/effective/saved GID and UID to 0 inside the newly entered user namespace.
    if unsafe { libc::setresgid(0, 0, 0) } < 0 {
        return Err(SysError::last_os("setresgid(0)"));
    }
    // SAFETY: Setting real/effective/saved UID to 0 inside the newly entered user namespace.
    if unsafe { libc::setresuid(0, 0, 0) } < 0 {
        return Err(SysError::last_os("setresuid(0)"));
    }
    Ok(())
}

/// Drops/switches the process's UID, GID, and supplementary groups inside a container `USER_NS`.
pub fn set_process_identity(uid: u32, gid: u32, supplementary_gids: &[u32]) -> SysResult<()> {
    let groups: Vec<libc::gid_t> = supplementary_gids
        .iter()
        .map(|&g| g as libc::gid_t)
        .collect();
    // SAFETY: `groups.as_ptr()` is valid for `groups.len()` elements across `setgroups(2)`.
    let grp_rc = unsafe { libc::setgroups(groups.len() as _, groups.as_ptr()) };
    if grp_rc < 0 {
        return Err(SysError::last_os("setgroups"));
    }
    // SAFETY: `gid` is a validated target group ID inside the container namespace.
    if unsafe { libc::setresgid(gid as libc::gid_t, gid as libc::gid_t, gid as libc::gid_t) } < 0 {
        return Err(SysError::last_os("setresgid"));
    }
    // SAFETY: `uid` is a validated target user ID inside the container namespace.
    if unsafe { libc::setresuid(uid as libc::uid_t, uid as libc::uid_t, uid as libc::uid_t) } < 0 {
        return Err(SysError::last_os("setresuid"));
    }
    Ok(())
}

/// Sets or clears `PR_SET_CHILD_SUBREAPER` on the calling process so orphaned descendants
/// (e.g., Container PID 1 after Intermediate Launcher exits) reparent cleanly to it.
pub fn prctl_set_child_subreaper(enabled: bool) -> SysResult<()> {
    let arg = if enabled { 1_usize } else { 0_usize };
    // SAFETY: `PR_SET_CHILD_SUBREAPER` takes an integer flag in `arg2` and zeros in remaining args.
    let rc = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, arg, 0, 0, 0) };
    if rc < 0 {
        return Err(SysError::last_os("prctl(PR_SET_CHILD_SUBREAPER)"));
    }
    Ok(())
}

/// Sets `PR_SET_PDEATHSIG` on the calling process so it receives `sig` when its parent exits.
pub fn prctl_set_pdeathsig(sig: libc::c_int) -> SysResult<()> {
    // SAFETY: `PR_SET_PDEATHSIG` takes a POSIX signal number in `arg2` and zeros in remaining args.
    let rc = unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, sig as libc::c_ulong, 0, 0, 0) };
    if rc < 0 {
        return Err(SysError::last_os("prctl(PR_SET_PDEATHSIG)"));
    }
    Ok(())
}

/// Race-free `PR_SET_PDEATHSIG`: installs `sig`, then checks `getppid() == expected_ppid`.
/// Returns an error if the parent already died before `prctl` took effect.
pub fn prctl_set_pdeathsig_checked(sig: libc::c_int, expected_ppid: u32) -> SysResult<()> {
    prctl_set_pdeathsig(sig)?;
    // SAFETY: `getppid(2)` has no parameters and cannot fail.
    let current_ppid = unsafe { libc::getppid() } as u32;
    // Across a `PID_NS` boundary (parent in outer host `PID_NS`, child in container `PID_NS`),
    // Linux reports `getppid() == 0` while the outer parent is alive and `1` if reparented on death.
    if current_ppid != expected_ppid && current_ppid != 0 {
        return Err(SysError::Io {
            op: "prctl(PR_SET_PDEATHSIG) parent died before arming",
            source: io::Error::from_raw_os_error(libc::ESRCH),
        });
    }
    Ok(())
}

/// Forks the current single-threaded process, returning `Ok(None)` in the child and `Ok(Some(pid))` in parent.
pub fn fork_process() -> SysResult<Option<u32>> {
    // SAFETY: Intended solely for single-threaded stage-2/enter helpers before execve.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(SysError::last_os("fork"));
    }
    if pid == 0 {
        Ok(None)
    } else {
        Ok(Some(pid as u32))
    }
}

/// Waits for `pid` via `waitpid(2)` (retrying `EINTR`) and returns POSIX exit status (`128 + sig` on signal).
pub fn waitpid_status(pid: u32) -> SysResult<i32> {
    let mut status: libc::c_int = 0;
    loop {
        // SAFETY: `status` is valid writable storage for `waitpid(2)`.
        let rc = unsafe { libc::waitpid(pid as libc::pid_t, &mut status, 0) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(SysError::Io {
                op: "waitpid",
                source: err,
            });
        }
        if libc::WIFEXITED(status) {
            return Ok(libc::WEXITSTATUS(status));
        }
        if libc::WIFSIGNALED(status) {
            return Ok(128 + libc::WTERMSIG(status));
        }
        return Ok(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_userns_map_arguments_before_proc_write() {
        assert!(userns_write_maps(0, 200_000, 65_536).is_err());
        assert!(userns_write_maps(1234, 200_000, 0).is_err());
        assert!(userns_write_maps(1234, u32::MAX, 10).is_err());
    }
}
