//! Single-threaded stage-2 helper spawning, readiness `(ns_pid, tun_fd)` handoff, and `Stage2Spec` construction.

use std::fs::OpenOptions;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use strata_protocol::ContainerConfig;
use strata_protocol::constants::DEFAULT_LOG_MAX_BYTES;
use strata_runtime::{Stage2Spec, fs_atomic, spec_pipe};
use strata_sys::{namespace, pidfd::PidFd, tun};

/// Builds the serialized `Stage2Spec` for launching a container's PID 1 init process.
pub(super) fn build_stage2_spec(id: &str, cfg: &ContainerConfig) -> Stage2Spec {
    Stage2Spec {
        container_id: id.to_owned(),
        mount_dir: cfg.mount_dir.clone(),
        hostname: cfg.hostname.clone(),
        oom_score_adj: cfg.oom_score_adj,
        cap_profile: cfg.cap_profile(),
        host_runtime: cfg.host_runtime,
        host_bridge: cfg.host_bridge,
        bind_data_local_tmp: cfg.bind_data_local_tmp,
        extra_char_devs: cfg.extra_char_devs.clone(),
        extra_mounts: cfg.extra_mounts.clone(),
        init_mode: cfg.init_mode,
        default_user: cfg.default_user.clone(),
        uid_map_start: cfg.uid_map_start,
        uid_map_count: cfg.uid_map_count,
        user: None,
        is_pid1_init: true,
        custom_init_command: !cfg.init_command.is_empty(),
        command: cfg.effective_init_command(),
        workdir: None,
        term: Some("xterm-256color".to_owned()),
    }
}

/// Spawned stage-2 container PID 1 supervisor handles and optional TUN descriptor.
#[derive(Debug)]
pub(super) struct Stage2Spawned {
    pub(super) child: Child,
    pub(super) ns_pid: u32,
    pub(super) pidfd: PidFd,
    pub(super) mnt_ns_inode: Option<u64>,
    pub(super) tun_fd: Option<OwnedFd>,
}

/// Spawns `stratad __init` with inherited spec/error/readiness descriptors and returns
/// the spawned container metadata and optional `NET_NS` TUN file descriptor.
pub(super) fn spawn_stage2_init(
    self_exe: &Path,
    log_path: &Path,
    spec: &Stage2Spec,
) -> Result<Stage2Spawned, String> {
    let _ = fs_atomic::rotate_log_file(log_path, DEFAULT_LOG_MAX_BYTES);
    let log_out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|e| format!("open log '{}': {e}", log_path.display()))?;
    let log_err = log_out
        .try_clone()
        .map_err(|e| format!("clone log fd: {e}"))?;

    let spec_fd = spec_pipe::create_spec_pipe(spec).map_err(|e| e.to_string())?;
    let (err_read, err_write) = spec_pipe::create_exec_error_pipe().map_err(|e| e.to_string())?;
    let (ready_parent, ready_child) =
        UnixStream::pair().map_err(|e| format!("create ready socketpair: {e}"))?;
    ready_parent
        .set_nonblocking(false)
        .map_err(|e| format!("set blocking ready_parent: {e}"))?;
    ready_child
        .set_nonblocking(false)
        .map_err(|e| format!("set blocking ready_child: {e}"))?;

    let spec_raw = spec_fd.as_raw_fd();
    let err_raw = err_write.as_raw_fd();
    let ready_raw = ready_child.as_raw_fd();

    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(self_exe);
    cmd.arg("__init")
        .arg("--spec-fd")
        .arg(spec_raw.to_string())
        .arg("--err-fd")
        .arg(err_raw.to_string())
        .arg("--ready-fd")
        .arg(ready_raw.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err));
    // SAFETY: Clears `FD_CLOEXEC` exclusively on this child's pipe/socket fds using async-signal-safe `fcntl`.
    unsafe {
        cmd.pre_exec(move || spec_pipe::clear_cloexec_pre_exec(&[spec_raw, err_raw, ready_raw]));
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn stage2 helper: {e}"))?;

    drop(spec_fd);
    drop(err_write);
    drop(ready_child);

    match spec_pipe::read_exec_error(err_read) {
        Ok(None) => {}
        Ok(Some(err_msg)) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err_msg);
        }
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err.to_string());
        }
    }

    let (ns_pid, tun_fd) = match tun::recv_pid_and_optional_fd(ready_parent.as_raw_fd()) {
        Ok(res) => res,
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("recv stage2 ready pid/tun: {err}"));
        }
    };

    let reaper_pid = child.id();
    let pidfd = match PidFd::open(reaper_pid) {
        Ok(pfd) => pfd,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("pidfd_open({reaper_pid}): {e}"));
        }
    };
    let mnt_ns_inode = namespace::read_ns_inode(ns_pid, "mnt").ok();
    Ok(Stage2Spawned {
        child,
        ns_pid,
        pidfd,
        mnt_ns_inode,
        tun_fd,
    })
}
