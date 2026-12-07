//! Container PID 1 signal supervision and lightweight zombie-reaping loop.

use std::convert::Infallible;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use strata_protocol::capabilities::InitMode;
use strata_sys::{namespace, pidfd::PidFd, tun};

use crate::error::{RuntimeError, RuntimeResult};

pub(super) fn run_lightweight_reaper_loop(_in_user_ns: bool) -> ! {
    // SAFETY: Installing signal mask for clean shutdown + zombie reaping in container PID 1.
    unsafe {
        let mut mask: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut mask);
        libc::sigaddset(&mut mask, libc::SIGTERM);
        libc::sigaddset(&mut mask, libc::SIGINT);
        libc::sigaddset(&mut mask, libc::SIGCHLD);
        libc::sigprocmask(libc::SIG_BLOCK, &mask, std::ptr::null_mut());
        let sfd = libc::signalfd(-1, &mask, libc::SFD_CLOEXEC);
        if sfd >= 0 {
            let mut info: libc::signalfd_siginfo = std::mem::zeroed();
            let size = std::mem::size_of::<libc::signalfd_siginfo>();
            loop {
                let n = libc::read(sfd, (&mut info as *mut libc::signalfd_siginfo).cast(), size);
                if n != size as isize {
                    break;
                }
                if info.ssi_signo == libc::SIGTERM as u32 || info.ssi_signo == libc::SIGINT as u32 {
                    libc::close(sfd);
                    libc::_exit(0);
                }
                while libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) > 0 {}
            }
            libc::close(sfd);
        }
        libc::_exit(0);
    }
}

pub(super) fn close_optional_fd(fd: Option<RawFd>) {
    if let Some(raw) = fd
        && raw >= 0
    {
        // SAFETY: Releases inherited pipe end before entering long-lived supervision or reaper loop.
        unsafe { libc::close(raw) };
    }
}

pub(super) fn write_child_error(err_fd: Option<RawFd>, message: &str) {
    crate::spec_pipe::report_exec_error(err_fd, message);
}

pub(super) fn report_ready_pid_and_fd(ready_fd: Option<RawFd>, ns_pid: u32, tun_fd: Option<RawFd>) {
    let Some(fd) = ready_fd else {
        return;
    };
    if fd < 0 {
        return;
    }
    // SAFETY: `ready_fd` is exclusively owned by the `__init` parent process.
    let sock = unsafe { OwnedFd::from_raw_fd(fd) };
    let _ = tun::send_pid_and_optional_fd(sock.as_raw_fd(), ns_pid, tun_fd);
}

pub(super) fn supervise_ns_pid(
    pidfd: &PidFd,
    ns_pid: u32,
    init_mode: InitMode,
) -> RuntimeResult<Infallible> {
    // SAFETY: Blocking `SIGTERM`, `SIGINT`, `SIGHUP` to forward cleanly via `signalfd` + `poll`.
    let sigfd = unsafe {
        let mut mask: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut mask);
        libc::sigaddset(&mut mask, libc::SIGTERM);
        libc::sigaddset(&mut mask, libc::SIGINT);
        libc::sigaddset(&mut mask, libc::SIGHUP);
        libc::sigprocmask(libc::SIG_BLOCK, &mask, std::ptr::null_mut());
        let fd = libc::signalfd(-1, &mask, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK);
        if fd < 0 {
            return Err(RuntimeError::Io {
                op: "signalfd",
                source: std::io::Error::last_os_error(),
            });
        }
        OwnedFd::from_raw_fd(fd)
    };

    let mut fds = [
        libc::pollfd {
            fd: pidfd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: sigfd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];

    loop {
        // SAFETY: `fds` points to valid `pollfd` entries for `pidfd` and `sigfd`.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            break;
        }
        if (fds[1].revents & libc::POLLIN) != 0 {
            // SAFETY: Reading fixed-size `signalfd_siginfo` structs from `sigfd`.
            unsafe {
                let mut info: libc::signalfd_siginfo = std::mem::zeroed();
                let size = std::mem::size_of::<libc::signalfd_siginfo>();
                while libc::read(
                    sigfd.as_raw_fd(),
                    (&mut info as *mut libc::signalfd_siginfo).cast(),
                    size,
                ) == size as isize
                {
                    let sig = info.ssi_signo as libc::c_int;
                    let forward = if sig == libc::SIGTERM && init_mode == InitMode::Systemd {
                        libc::SIGRTMIN() + 3
                    } else {
                        sig
                    };
                    let _ = namespace::send_signal(ns_pid, forward);
                }
            }
        }
        if (fds[0].revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0 {
            break;
        }
    }

    let code = namespace::waitpid_status(ns_pid).unwrap_or(1);
    // SAFETY: `__init` parent exits with Container PID 1's status.
    unsafe { libc::_exit(code) }
}
