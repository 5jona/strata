//! Single-threaded `setns` container re-entry with `fork()`, `PR_SET_PDEATHSIG`,
//! container-namespace PTY allocation (`--pty-sock`), and dynamic user resolution.

#[path = "enter/user.rs"]
mod user;

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use serde::{Deserialize, Serialize};
use strata_protocol::capabilities::{CapProfile, InitMode};
use strata_sys::{caps, cgroup, namespace, pidfd::PidFd, pty};

use crate::error::{RuntimeError, RuntimeResult};
use crate::spec_pipe;

pub(crate) use user::{exec_container_command, resolve_container_user};

/// Serialized specification for entering an already-running container's namespaces.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnterSpec {
    pub container_id: String,
    pub ns_pid: u32,
    pub cap_profile: CapProfile,
    #[serde(default)]
    pub init_mode: InitMode,
    #[serde(default)]
    pub in_user_ns: bool,
    #[serde(default)]
    pub user: Option<String>,
    pub command: Vec<String>,
    pub workdir: Option<String>,
    pub term: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub pty_ctty: bool,
    #[serde(default)]
    pub new_session: bool,
    #[serde(default)]
    pub pty_cols: Option<u16>,
    #[serde(default)]
    pub pty_rows: Option<u16>,
}

/// Reads an `EnterSpec` from `spec_fd`, marks optional `err_fd`/`pty_sock` as `FD_CLOEXEC`, and enters.
pub fn run_enter_from_fd(
    spec_fd: RawFd,
    err_fd: Option<RawFd>,
    pty_sock: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    if let Some(fd) = err_fd {
        spec_pipe::mark_cloexec(fd)?;
    }
    if let Some(fd) = pty_sock {
        spec_pipe::mark_cloexec(fd)?;
    }
    let spec: EnterSpec = spec_pipe::read_spec_fd(spec_fd)?;
    run_enter_with_pty(&spec, err_fd, pty_sock)
}

/// Joins the target container's cgroup and namespaces directly (`strata enter` / `exec` / `py`).
pub fn run_enter(spec: &EnterSpec) -> RuntimeResult<Infallible> {
    run_enter_with_pty(spec, None, None)
}

fn run_enter_with_pty(
    spec: &EnterSpec,
    err_fd: Option<RawFd>,
    pty_sock: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    if spec.command.is_empty() {
        return Err(RuntimeError::InvalidArgument(
            "enter command must not be empty".to_owned(),
        ));
    }
    if spec.ns_pid <= 1 || !namespace::pid_exists(spec.ns_pid) {
        return Err(RuntimeError::ProcessNotRunning(spec.ns_pid));
    }

    let _ = cgroup::attach_pid_to_container_cgroup(&spec.container_id, std::process::id());
    let isolate_net = spec.in_user_ns;
    namespace::enter_container_namespaces(spec.ns_pid, isolate_net)
        .map_err(RuntimeError::from_sys)?;
    // Place `pid_A` in its own process group (`pgid == pid_A`) so service/PTY cleanup signals reach it.
    let _ = pty::set_own_process_group();

    let parent_pid = std::process::id();
    // Block forwarded signals before `fork()` so `pid_A` receives them race-free via `signalfd`.
    let prev_mask = block_forward_signals();

    match namespace::fork_process().map_err(RuntimeError::from_sys)? {
        None => {
            if let Err(err) = namespace::prctl_set_pdeathsig_checked(libc::SIGKILL, parent_pid) {
                report_child_error(err_fd, &err.to_string());
            }
            restore_signal_mask(&prev_mask);
            let Err(err) = run_entered_child(spec, pty_sock);
            report_child_error(err_fd, &err.to_string());
        }
        Some(pid_b) => {
            if let Some(fd) = err_fd {
                // SAFETY: Parent closes `err_fd` so `stratad` observes EOF only when `pid_B` execs.
                unsafe { libc::close(fd) };
            }
            if let Some(fd) = pty_sock {
                // SAFETY: Parent closes `pty_sock` so `pid_B` exclusively owns the child end.
                unsafe { libc::close(fd) };
            }
            forward_signals_and_wait(pid_b)
        }
    }
}

fn run_entered_child(spec: &EnterSpec, pty_sock: Option<RawFd>) -> RuntimeResult<Infallible> {
    let identity = resolve_container_user(spec.user.as_deref());

    if let Some(sock_fd) = pty_sock {
        let cols = spec.pty_cols.unwrap_or(120).max(20);
        let rows = spec.pty_rows.unwrap_or(36).max(5);
        let pair = pty::open_pty(cols, rows).map_err(RuntimeError::from_sys)?;
        pty::send_fd(sock_fd, pair.master.as_raw_fd()).map_err(RuntimeError::from_sys)?;
        drop(pair.master);
        // SAFETY: Done passing PTY master fd over `pty_sock`.
        unsafe { libc::close(sock_fd) };
        let slave_fd = pair.slave.as_raw_fd();
        pty::setup_controlling_tty(slave_fd).map_err(RuntimeError::from_sys)?;
        // Own `/dev/pts/N` by target container UID and `tty` group (5) before dropping privileges.
        let _ = pty::fchown_fd(slave_fd, identity.uid, 5);
        dup_stdio_from(slave_fd)?;
        drop(pair.slave);
    } else if spec.pty_ctty {
        pty::setup_controlling_tty(0).map_err(RuntimeError::from_sys)?;
    } else if spec.new_session {
        pty::create_new_session().map_err(RuntimeError::from_sys)?;
    } else {
        let _ = pty::set_own_process_group();
    }

    if identity.uid == 0 {
        if spec.in_user_ns {
            namespace::set_process_identity(0, 0, &identity.supp_gids)
                .map_err(RuntimeError::from_sys)?;
        }
        caps::apply_cap_profile_for(spec.cap_profile, spec.init_mode, spec.in_user_ns)
            .map_err(RuntimeError::from_sys)?;
    } else {
        namespace::set_process_identity(identity.uid, identity.gid, &identity.supp_gids)
            .map_err(RuntimeError::from_sys)?;
    }

    exec_container_command(
        &spec.command,
        spec.term.as_deref(),
        spec.workdir.as_deref(),
        Some(&spec.env),
        &identity,
    )
}

fn dup_stdio_from(fd: RawFd) -> RuntimeResult<()> {
    for target in [0, 1, 2] {
        // SAFETY: `fd` is an open PTY slave descriptor duped onto stdio descriptors 0/1/2.
        let rc = unsafe { libc::dup2(fd, target) };
        if rc < 0 {
            return Err(RuntimeError::Io {
                op: "dup2 pty slave",
                source: std::io::Error::last_os_error(),
            });
        }
    }
    Ok(())
}

fn report_child_error(err_fd: Option<RawFd>, msg: &str) -> ! {
    spec_pipe::report_exec_error(err_fd, msg);
    eprintln!("strata enter error: {msg}");
    // SAFETY: Child exits immediately after reporting pre-exec error.
    unsafe { libc::_exit(1) }
}

fn block_forward_signals() -> libc::sigset_t {
    // SAFETY: Standard `sigset_t` initialization and `SIG_BLOCK`.
    unsafe {
        let mut mask: libc::sigset_t = std::mem::zeroed();
        let mut prev: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut mask);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGWINCH] {
            libc::sigaddset(&mut mask, sig);
        }
        libc::sigprocmask(libc::SIG_BLOCK, &mask, &mut prev);
        prev
    }
}

fn restore_signal_mask(prev: &libc::sigset_t) {
    // SAFETY: Restores previous signal mask in child `pid_B`.
    unsafe {
        libc::sigprocmask(libc::SIG_SETMASK, prev, std::ptr::null_mut());
    }
}

fn forward_signals_and_wait(pid_b: u32) -> ! {
    let pidfd = PidFd::open(pid_b).ok();
    // SAFETY: Creating non-blocking `signalfd` for already-blocked signals in `pid_A`.
    let sigfd = unsafe {
        let mut mask: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut mask);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGWINCH] {
            libc::sigaddset(&mut mask, sig);
        }
        let fd = libc::signalfd(-1, &mask, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK);
        (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))
    };

    if let (Some(pfd), Some(sfd)) = (pidfd, sigfd) {
        let mut fds = [
            libc::pollfd {
                fd: pfd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: sfd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            // SAFETY: `fds` points to valid `pollfd` structs for `pfd` and `sfd`.
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if rc < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if (fds[1].revents & libc::POLLIN) != 0 {
                // SAFETY: Reading `signalfd_siginfo` entries from `sfd`.
                unsafe {
                    let mut info: libc::signalfd_siginfo = std::mem::zeroed();
                    let size = std::mem::size_of::<libc::signalfd_siginfo>();
                    while libc::read(
                        sfd.as_raw_fd(),
                        (&mut info as *mut libc::signalfd_siginfo).cast(),
                        size,
                    ) == size as isize
                    {
                        let _ = pty::signal_process_group(pid_b, info.ssi_signo as libc::c_int);
                    }
                }
            }
            if (fds[0].revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0 {
                break;
            }
        }
    }

    let code = namespace::waitpid_status(pid_b).unwrap_or(1);
    let _ = std::io::stdout().flush();
    // SAFETY: `pid_A` exits with `pid_B`'s status code.
    unsafe { libc::_exit(code) }
}
