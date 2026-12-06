//! Stage-2 Phase 2: Intermediate Launcher, Container PID 1 `pivot_root`/mounts, and Parent Reaper.

#[path = "reaper.rs"]
mod reaper;

use std::convert::Infallible;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::process::Command;

use strata_protocol::capabilities::InitMode;
use strata_sys::{caps, devfs, mount, namespace, pidfd::PidFd, tun};

use self::reaper::{
    close_optional_fd, report_ready_pid_and_fd, run_lightweight_reaper_loop, supervise_ns_pid,
    write_child_error,
};
use crate::enter::{exec_container_command, resolve_container_user};
use crate::error::{RuntimeError, RuntimeResult};
use crate::fs_atomic::ensure_dir_mode;
use crate::stage2::Stage2Spec;
use crate::stage2::setup::create_pipe;

const SYSTEMD_INIT_CANDIDATES: &[&str] = &["/sbin/init", "/lib/systemd/systemd"];

/// Spawns Intermediate Launcher (entering `userns_fd` FIRST, then unsharing all container namespaces)
/// which forks Container PID 1 (`Child A`) and exits; `__init` parent configures TUN and reaps `Child A`.
pub(super) fn launch_and_supervise_userns_pid1(
    spec: &Stage2Spec,
    userns_fd: OwnedFd,
    host_dev_fd: OwnedFd,
    err_fd: Option<RawFd>,
    ready_fd: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    namespace::prctl_set_child_subreaper(true).map_err(RuntimeError::from_sys)?;
    let (pid_r, pid_w) = create_pipe()?;
    let (net_r, net_w) = create_pipe()?;

    match namespace::fork_process().map_err(RuntimeError::from_sys)? {
        None => {
            drop(pid_r);
            drop(net_w);
            drop(host_dev_fd);
            run_intermediate_launcher(spec, userns_fd, pid_w, net_r, err_fd, ready_fd)
        }
        Some(launcher_pid) => {
            drop(pid_w);
            drop(net_r);
            drop(userns_fd);
            run_parent_reaper(
                spec,
                launcher_pid,
                pid_r,
                net_w,
                host_dev_fd,
                err_fd,
                ready_fd,
            )
        }
    }
}

/// Runs foreground `host_runtime` PID 1 (`Child A`) with `__init` parent reaper + `ready_fd`.
pub(super) fn launch_and_supervise_host_runtime_pid1(
    spec: &Stage2Spec,
    mount_dir: &Path,
    err_fd: Option<RawFd>,
    ready_fd: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    namespace::prctl_set_child_subreaper(true).map_err(RuntimeError::from_sys)?;
    let _ = namespace::unshare_container_namespaces(false, true).map_err(RuntimeError::from_sys)?;
    mount::make_rprivate(Path::new("/")).map_err(RuntimeError::from_sys)?;
    devfs::setup_host_runtime_virtual_fs(mount_dir).map_err(RuntimeError::from_sys)?;
    crate::stage2::setup::mount_optional_host_binds(spec, mount_dir, None)?;

    match namespace::fork_process().map_err(RuntimeError::from_sys)? {
        None => run_host_runtime_child(spec, mount_dir, err_fd, ready_fd),
        Some(ns_pid) => {
            let pidfd = PidFd::open(ns_pid).map_err(RuntimeError::from_sys)?;
            report_ready_pid_and_fd(ready_fd, ns_pid, None);
            close_optional_fd(err_fd);
            supervise_ns_pid(pidfd, ns_pid, spec.init_mode)
        }
    }
}

fn run_intermediate_launcher(
    spec: &Stage2Spec,
    userns_fd: OwnedFd,
    pid_w: OwnedFd,
    net_r: OwnedFd,
    err_fd: Option<RawFd>,
    ready_fd: Option<RawFd>,
) -> ! {
    close_optional_fd(ready_fd);
    let fail = |msg: &str| -> ! {
        write_child_error(err_fd, msg);
        eprintln!("strata stage2 launcher: {msg}");
        // SAFETY: Launcher exits immediately on setup failure before PID 1 fork.
        unsafe { libc::_exit(1) };
    };

    if let Err(err) = namespace::enter_user_namespace(userns_fd.as_raw_fd()) {
        fail(&err.to_string());
    }
    drop(userns_fd);
    if let Err(err) = namespace::set_process_identity(0, 0, &[]) {
        fail(&err.to_string());
    }
    if let Err(err) = namespace::unshare_container_namespaces(true, true) {
        fail(&err.to_string());
    }

    match namespace::fork_process() {
        Ok(None) => {
            drop(pid_w);
            let Err(err) = run_userns_pid1(spec, net_r, err_fd);
            write_child_error(err_fd, &err.to_string());
            eprintln!("strata stage2 pid1: {err}");
            // SAFETY: Child A must never return into parent reaper logic.
            unsafe { libc::_exit(1) };
        }
        Ok(Some(ns_pid)) => {
            drop(net_r);
            let mut w = File::from(pid_w);
            let _ = writeln!(w, "{ns_pid}");
            let _ = w.flush();
            // SAFETY: Launcher exits immediately so Child A reparents to `__init` subreaper.
            unsafe { libc::_exit(0) };
        }
        Err(err) => fail(&err.to_string()),
    }
}

fn run_userns_pid1(
    spec: &Stage2Spec,
    net_r: OwnedFd,
    err_fd: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    if !Path::new("/proc").is_dir() {
        ensure_dir_mode(Path::new("/proc"), 0o555)?;
    }
    mount::mount(
        Some(Path::new("proc")),
        Path::new("/proc"),
        Some("proc"),
        libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
        None,
    )
    .map_err(RuntimeError::from_sys)?;

    let isolate_net = !spec.host_runtime;
    if isolate_net {
        if !Path::new("/sys").is_dir() {
            ensure_dir_mode(Path::new("/sys"), 0o555)?;
        }
        mount::mount(
            Some(Path::new("sysfs")),
            Path::new("/sys"),
            Some("sysfs"),
            libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
            None,
        )
        .map_err(RuntimeError::from_sys)?;
    }

    if !Path::new("/sys/fs/cgroup").is_dir() {
        ensure_dir_mode(Path::new("/sys/fs/cgroup"), 0o755)?;
    }
    mount::mount(
        Some(Path::new("cgroup2")),
        Path::new("/sys/fs/cgroup"),
        Some("cgroup2"),
        libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
        None,
    )
    .map_err(RuntimeError::from_sys)?;

    devfs::mount_container_devpts(Path::new("/dev/pts")).map_err(RuntimeError::from_sys)?;

    let _ = ensure_dir_mode(Path::new("/dev/mqueue"), 0o1777);
    let _ = mount::mount(
        Some(Path::new("mqueue")),
        Path::new("/dev/mqueue"),
        Some("mqueue"),
        libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
        None,
    );

    namespace::set_hostname(&spec.hostname).map_err(RuntimeError::from_sys)?;
    caps::apply_cap_profile_for(spec.cap_profile, spec.init_mode, true)
        .map_err(RuntimeError::from_sys)?;

    // Wait for `__init` parent reaper to attach and configure `lo` + `eth0` in `NET_NS`
    // so `systemd` boots with networking interfaces already UP.
    let mut ready_byte = [0_u8; 1];
    let read_n = File::from(net_r)
        .read(&mut ready_byte)
        .map_err(|source| RuntimeError::Io {
            op: "read net_ready pipe",
            source,
        })?;
    if read_n == 0 || ready_byte[0] != 1 {
        return Err(RuntimeError::InvalidArgument(
            "host TUN setup aborted before PID 1 exec".to_owned(),
        ));
    }

    exec_pid1_or_session(spec, true, err_fd)
}

fn run_host_runtime_child(
    spec: &Stage2Spec,
    mount_dir: &Path,
    err_fd: Option<RawFd>,
    ready_fd: Option<RawFd>,
) -> ! {
    close_optional_fd(ready_fd);
    let inner = (|| -> RuntimeResult<Infallible> {
        std::env::set_current_dir(mount_dir).map_err(|source| RuntimeError::Io {
            op: "chdir(mount_dir)",
            source,
        })?;
        mount::pivot_root_in_place().map_err(RuntimeError::from_sys)?;
        namespace::set_hostname(&spec.hostname).map_err(RuntimeError::from_sys)?;
        caps::apply_cap_profile_for(spec.cap_profile, spec.init_mode, false)
            .map_err(RuntimeError::from_sys)?;
        exec_pid1_or_session(spec, false, err_fd)
    })();
    let Err(err) = inner;
    write_child_error(err_fd, &err.to_string());
    eprintln!("strata stage2 host-runtime child: {err}");
    // SAFETY: Child exits on failure.
    unsafe { libc::_exit(1) };
}

fn exec_pid1_or_session(
    spec: &Stage2Spec,
    in_user_ns: bool,
    err_fd: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    if !spec.is_pid1_init {
        let target_user = spec.user.as_deref().unwrap_or(&spec.default_user);
        let identity = resolve_container_user(Some(target_user));
        if identity.uid != 0 {
            namespace::set_process_identity(identity.uid, identity.gid, &identity.supp_gids)
                .map_err(RuntimeError::from_sys)?;
        }
        return exec_container_command(
            &spec.command,
            spec.term.as_deref(),
            spec.workdir.as_deref(),
            None,
            &identity,
        );
    }

    if spec.init_mode == InitMode::Systemd
        && let Some(init_bin) = SYSTEMD_INIT_CANDIDATES
            .iter()
            .find(|p| Path::new(p).is_file())
    {
        let _ = std::env::set_current_dir("/");
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new(init_bin);
        cmd.arg0("init")
            .env_clear()
            .env(
                "PATH",
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            )
            .env("container", "strata")
            .env("TERM", spec.term.as_deref().unwrap_or("xterm-256color"));
        let err = cmd.exec();
        return Err(RuntimeError::Io {
            op: "execve systemd init",
            source: err,
        });
    }

    if spec.init_mode == InitMode::Lightweight && !spec.custom_init_command {
        // Close `err_fd` before entering the non-execve PID 1 reaper loop so `stratad` sees EOF.
        close_optional_fd(err_fd);
        run_lightweight_reaper_loop(in_user_ns);
    }

    let identity = resolve_container_user(Some("root"));
    exec_container_command(
        &spec.command,
        spec.term.as_deref(),
        spec.workdir.as_deref(),
        None,
        &identity,
    )
}

fn run_parent_reaper(
    spec: &Stage2Spec,
    launcher_pid: u32,
    pid_r: OwnedFd,
    net_w: OwnedFd,
    host_dev_fd: OwnedFd,
    err_fd: Option<RawFd>,
    ready_fd: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    let mut reader = File::from(pid_r);
    let mut raw = String::new();
    let _ = reader.read_to_string(&mut raw);
    let _ = namespace::waitpid_status(launcher_pid);

    let ns_pid = raw.trim().parse::<u32>().map_err(|_| {
        RuntimeError::InvalidArgument("stage2 launcher exited without reporting ns_pid".to_owned())
    })?;
    let pidfd = match PidFd::open(ns_pid) {
        Ok(pfd) => pfd,
        Err(err) => {
            drop(host_dev_fd);
            drop(net_w);
            close_optional_fd(ready_fd);
            let _ = namespace::send_signal(ns_pid, libc::SIGKILL);
            let _ = namespace::waitpid_status(ns_pid);
            return Err(RuntimeError::from_sys(err));
        }
    };

    let tun_fd = if ready_fd.is_some() {
        let net_cfg = tun::ContainerNetConfig::default();
        let res =
            tun::open_and_configure_container_tun(ns_pid, Some(host_dev_fd.as_raw_fd()), &net_cfg);
        drop(host_dev_fd);
        match res {
            Ok(fd) => Some(fd),
            Err(err) => {
                drop(net_w);
                close_optional_fd(ready_fd);
                let _ = namespace::send_signal(ns_pid, libc::SIGKILL);
                let _ = namespace::waitpid_status(ns_pid);
                return Err(RuntimeError::from_sys(err));
            }
        }
    } else {
        drop(host_dev_fd);
        None
    };

    let mut nw = File::from(net_w);
    let _ = nw.write_all(&[1]);
    drop(nw);

    report_ready_pid_and_fd(ready_fd, ns_pid, tun_fd.as_ref().map(AsRawFd::as_raw_fd));
    drop(tun_fd);
    // Close `err_fd` before blocking in `supervise_ns_pid` so `stratad` sees EOF without deadlock.
    close_optional_fd(err_fd);
    supervise_ns_pid(pidfd, ns_pid, spec.init_mode)
}
