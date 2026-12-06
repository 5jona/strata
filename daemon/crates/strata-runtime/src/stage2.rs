//! Single-threaded two-phase stage-2 container initializer (`USER_NS`, `idmap`, `pivot_root`, `systemd`).

#[path = "stage2/pid1.rs"]
mod pid1;
#[path = "stage2/setup.rs"]
mod setup;

use std::convert::Infallible;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::path::Path;

use serde::{Deserialize, Serialize};
use strata_protocol::capabilities::{CapProfile, InitMode};
use strata_protocol::config::BindMount;
use strata_protocol::constants::{
    DEFAULT_CONTAINER_USER, DEFAULT_UID_MAP_COUNT, DEFAULT_UID_MAP_START,
};

use crate::error::{RuntimeError, RuntimeResult};
use crate::spec_pipe;

fn default_user_str() -> String {
    DEFAULT_CONTAINER_USER.to_owned()
}

fn default_uid_start() -> u32 {
    DEFAULT_UID_MAP_START
}

fn default_uid_count() -> u32 {
    DEFAULT_UID_MAP_COUNT
}

/// Serialized launch specification passed to a single-threaded stage-2 helper over a pipe.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stage2Spec {
    pub container_id: String,
    pub mount_dir: String,
    pub hostname: String,
    pub oom_score_adj: Option<i32>,
    pub cap_profile: CapProfile,
    pub host_runtime: bool,
    #[serde(default)]
    pub host_bridge: bool,
    pub bind_data_local_tmp: bool,
    pub extra_char_devs: Vec<String>,
    pub extra_mounts: Vec<BindMount>,
    #[serde(default)]
    pub init_mode: InitMode,
    #[serde(default = "default_user_str")]
    pub default_user: String,
    #[serde(default = "default_uid_start")]
    pub uid_map_start: u32,
    #[serde(default = "default_uid_count")]
    pub uid_map_count: u32,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub is_pid1_init: bool,
    #[serde(default)]
    pub custom_init_command: bool,
    pub command: Vec<String>,
    pub workdir: Option<String>,
    pub term: Option<String>,
}

/// Reads a `Stage2Spec` from `spec_fd`, marks optional `err_fd`/`ready_fd` as `FD_CLOEXEC`,
/// and runs two-phase stage-2 isolation.
pub fn run_stage2_from_fd(
    spec_fd: RawFd,
    err_fd: Option<RawFd>,
    ready_fd: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    if let Some(fd) = err_fd {
        spec_pipe::mark_cloexec(fd)?;
    }
    if let Some(fd) = ready_fd {
        spec_pipe::mark_cloexec(fd)?;
    }
    let spec: Stage2Spec = spec_pipe::read_spec_fd(spec_fd)?;
    run_stage2_with_ready(spec, err_fd, ready_fd)
}

/// Executes full progressive container isolation in a single-threaded process.
pub fn run_stage2(spec: Stage2Spec) -> RuntimeResult<Infallible> {
    run_stage2_with_ready(spec, None, None)
}

fn run_stage2_with_ready(
    spec: Stage2Spec,
    err_fd: Option<RawFd>,
    ready_fd: Option<RawFd>,
) -> RuntimeResult<Infallible> {
    if !spec.is_pid1_init && spec.command.is_empty() {
        return Err(RuntimeError::InvalidArgument(
            "stage2 command must not be empty".to_owned(),
        ));
    }

    let mount_dir = Path::new(&spec.mount_dir);
    if !mount_dir.is_dir() {
        return Err(RuntimeError::InvalidRootfs(
            mount_dir.to_path_buf(),
            "mount directory does not exist",
        ));
    }

    setup::setup_container_cgroup(&spec);

    if spec.host_runtime {
        return pid1::launch_and_supervise_host_runtime_pid1(&spec, mount_dir, err_fd, ready_fd);
    }

    let host_dev_fd = open_host_dev_dir()?;
    let userns_fd = setup::create_userns_fd(spec.uid_map_start, spec.uid_map_count)?;
    setup::assemble_userns_mount_tree(&spec, mount_dir, &userns_fd)?;
    pid1::launch_and_supervise_userns_pid1(&spec, userns_fd, host_dev_fd, err_fd, ready_fd)
}

fn open_host_dev_dir() -> RuntimeResult<OwnedFd> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    // SAFETY: `c"/dev"` is a static NUL-terminated path opened read-only for `openat` TUN access.
    let fd = unsafe { libc::open(c"/dev".as_ptr(), flags) };
    if fd < 0 {
        return Err(RuntimeError::Io {
            op: "open host /dev dir",
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `fd` is a newly opened directory descriptor with `O_CLOEXEC`.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}
