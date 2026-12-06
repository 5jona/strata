//! Per-container `host-exec` Unix domain socket bridge with `SCM_RIGHTS` stdio forwarding.

#[path = "host_exec/scm.rs"]
mod scm;

use std::ffi::CString;
use std::fs;
use std::io::ErrorKind;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use strata_protocol::ContainerConfig;
use strata_protocol::constants::{container_bridge_host_dir, container_bridge_host_sock};
use strata_runtime::fs_atomic::ensure_dir_mode;
use strata_sys::procfs;
use tokio::io::unix::AsyncFd;
use tokio::sync::watch;

use scm::{HostExecHeader, read_header_and_fds};

const NSENTER_BIN: &str = "/system/bin/nsenter";

/// Spawns a per-container `host-exec` socket listener inside `/data/adb/strata/run/bridge/<id>/`
/// and returns a `watch::Sender<bool>` stop handle.
pub(crate) fn spawn_host_exec_bridge(
    container_id: &str,
    cfg: &ContainerConfig,
) -> Result<watch::Sender<bool>, String> {
    let dir_str = container_bridge_host_dir(container_id);
    let sock_str = container_bridge_host_sock(container_id);
    let dir_path = PathBuf::from(&dir_str);
    let sock_path = PathBuf::from(&sock_str);

    ensure_dir_mode(&dir_path, 0o755).map_err(|e| format!("create bridge dir: {e}"))?;
    let _ = fs::remove_file(&sock_path);

    let std_listener = std::os::unix::net::UnixListener::bind(&sock_path)
        .map_err(|e| format!("bind host-exec sock '{}': {e}", sock_path.display()))?;
    std_listener
        .set_nonblocking(true)
        .map_err(|e| format!("setnonblocking host-exec sock: {e}"))?;

    let owner_uid = if cfg.host_runtime {
        0
    } else {
        cfg.uid_map_start
    };
    chown_path(&sock_path, owner_uid, owner_uid)?;
    // Allow non-root container users (`defaultUser`) to connect; `SO_PEERCRED` enforces UID range isolation.
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o666))
        .map_err(|e| format!("chmod host-exec sock: {e}"))?;

    let uid_min = owner_uid;
    let uid_max = if cfg.host_runtime {
        0
    } else {
        cfg.uid_map_start.saturating_add(cfg.uid_map_count)
    };
    let (stop_tx, mut stop_rx) = watch::channel(false);

    tokio::spawn(async move {
        // SAFETY: `std_listener` owns its non-blocking Unix listener fd exclusively.
        let Ok(async_listener) = (unsafe { AsyncFd::register(std_listener) }) else {
            let _ = fs::remove_file(&sock_path);
            return;
        };

        loop {
            if *stop_rx.borrow() {
                break;
            }
            let ready = tokio::select! {
                _ = stop_rx.changed() => break,
                res = async_listener.readable() => res,
            };
            let Ok(mut guard) = ready else {
                break;
            };
            match guard.get_inner().accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    tokio::task::spawn_blocking(move || {
                        handle_connection(stream, uid_min, uid_max);
                    });
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    guard.clear_ready();
                }
                Err(_) => break,
            }
        }
        let _ = fs::remove_file(&sock_path);
    });

    Ok(stop_tx)
}

fn handle_connection(stream: StdUnixStream, uid_min: u32, uid_max: u32) {
    use std::io::Write;

    let peer_uid = match procfs::peer_cred_uid(stream.as_raw_fd()) {
        Ok(uid) => uid,
        Err(err) => {
            let mut s = stream;
            let _ = writeln!(s, "{{\"exitCode\":126,\"error\":\"peercred: {err}\"}}");
            return;
        }
    };
    let allowed = peer_uid == 0 || (peer_uid >= uid_min && peer_uid < uid_max);
    if !allowed {
        let mut s = stream;
        let _ = writeln!(s, "{{\"exitCode\":126,\"error\":\"permission denied\"}}");
        return;
    }

    let (header, fds) = match read_header_and_fds(stream.as_raw_fd()) {
        Ok(v) => v,
        Err(err) => {
            let mut s = stream;
            let _ = writeln!(
                s,
                "{}",
                serde_json::json!({ "exitCode": 127, "error": err })
            );
            return;
        }
    };

    let code = execute_host_command(&header, fds);
    let mut s = stream;
    let _ = writeln!(s, "{{\"exitCode\":{code}}}");
    let _ = s.flush();
}

fn execute_host_command(header: &HostExecHeader, mut fds: Vec<OwnedFd>) -> i32 {
    if header.cmd.trim().is_empty() {
        return 2;
    }

    let (stdin_cfg, stdout_cfg, stderr_cfg) = if fds.len() >= 3 {
        let err_fd = fds.remove(2);
        let out_fd = fds.remove(1);
        let in_fd = fds.remove(0);
        (Stdio::from(in_fd), Stdio::from(out_fd), Stdio::from(err_fd))
    } else {
        (Stdio::null(), Stdio::null(), Stdio::null())
    };

    let mut cmd = if Path::new(NSENTER_BIN).is_file() {
        let mut c = Command::new(NSENTER_BIN);
        // Toybox `/system/bin/nsenter` supports `-t`, `-m`, `-u`, `-C` (not util-linux `-T/-r/-w`).
        c.args(["-t", "1", "-m", "-u", "-C", "--"])
            .arg(&header.cmd)
            .args(&header.args);
        c
    } else {
        let mut c = Command::new(&header.cmd);
        c.args(&header.args);
        c
    };

    cmd.stdin(stdin_cfg)
        .stdout(stdout_cfg)
        .stderr(stderr_cfg)
        .env_clear();

    for (k, v) in default_host_env() {
        cmd.env(k, v);
    }
    for entry in &header.env {
        if let Some((k, v)) = entry.split_once('=')
            && !k.is_empty()
            && k != "PATH"
        {
            cmd.env(k, v);
        }
    }
    if let Some(cwd) = &header.cwd
        && Path::new(cwd).is_dir()
    {
        cmd.current_dir(cwd);
    }

    match cmd.status() {
        Ok(st) => st.code().unwrap_or(1),
        Err(err) => {
            eprintln!("stratad host-exec spawn '{}': {err}", header.cmd);
            127
        }
    }
}

fn default_host_env() -> Vec<(&'static str, String)> {
    let env_or = |k: &str, d: &str| {
        std::env::var(k)
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| d.to_owned())
    };
    vec![
        (
            "PATH",
            "/product/bin:/apex/com.android.runtime/bin:/apex/com.android.art/bin:/apex/com.android.virt/bin:/system_ext/bin:/system/bin:/system/xbin:/odm/bin:/vendor/bin:/vendor/xbin:/data/adb/ksu/bin".to_owned(),
        ),
        ("ANDROID_ROOT", env_or("ANDROID_ROOT", "/system")),
        ("ANDROID_DATA", env_or("ANDROID_DATA", "/data")),
        ("ANDROID_STORAGE", env_or("ANDROID_STORAGE", "/storage")),
        ("TMPDIR", "/data/local/tmp".to_owned()),
        ("HOME", "/".to_owned()),
        ("USER", "root".to_owned()),
    ]
}

fn chown_path(path: &Path, uid: u32, gid: u32) -> Result<(), String> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| format!("invalid path '{}'", path.display()))?;
    // SAFETY: `c_path` is a valid NUL-terminated path string.
    let rc = unsafe { libc::chown(c_path.as_ptr(), uid as libc::uid_t, gid as libc::gid_t) };
    if rc < 0 {
        return Err(format!(
            "chown '{}': {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::{FromRawFd, RawFd};

    #[test]
    fn host_exec_server_executes_command_with_scm_rights_fds() {
        let (sock_a, sock_b) = StdUnixStream::pair().expect("pair");
        let (pipe_r, pipe_w) = os_pipe_pair();
        let (err_r, err_w) = os_pipe_pair();
        let (in_r, _in_w) = os_pipe_pair();

        let server = std::thread::spawn(move || {
            // SAFETY: `geteuid(2)` has no preconditions and cannot fail.
            let uid = unsafe { libc::geteuid() };
            handle_connection(sock_a, uid, uid + 1);
        });

        let header = serde_json::json!({
            "cmd": "/bin/sh",
            "args": ["-c", "printf 'host-exec-bridge-ok'"],
            "env": [],
        });
        let mut payload = serde_json::to_vec(&header).expect("json");
        payload.push(b'\n');
        let fds = [in_r.as_raw_fd(), pipe_w.as_raw_fd(), err_w.as_raw_fd()];
        send_msg_with_fds(sock_b.as_raw_fd(), &payload, &fds);
        drop(in_r);
        drop(pipe_w);
        drop(err_w);

        let mut resp = String::new();
        use std::io::Read;
        std::io::BufReader::new(&sock_b)
            .read_to_string(&mut resp)
            .expect("read resp");
        assert!(resp.contains("\"exitCode\":0"), "resp: {resp}");

        let mut out = String::new();
        std::fs::File::from(pipe_r)
            .read_to_string(&mut out)
            .expect("read stdout");
        assert_eq!(out, "host-exec-bridge-ok");
        drop(err_r);
        server.join().expect("join");
    }

    fn send_msg_with_fds(sock_fd: RawFd, payload: &[u8], fds: &[RawFd]) {
        let fds_bytes = std::mem::size_of_val(fds);
        // SAFETY: `CMSG_SPACE` computes aligned buffer size for `SCM_RIGHTS`.
        let space = unsafe { libc::CMSG_SPACE(fds_bytes as _) } as usize;
        let mut cmsg_buf = vec![0_u8; space];
        let mut iov = libc::iovec {
            iov_base: payload.as_ptr().cast::<libc::c_void>().cast_mut(),
            iov_len: payload.len(),
        };
        // SAFETY: Zero-initialized `msghdr` populated with valid `iovec` + `cmsg_buf`.
        unsafe {
            let mut msg: libc::msghdr = std::mem::zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = cmsg_buf.as_mut_ptr().cast();
            msg.msg_controllen = cmsg_buf.len() as _;
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            assert!(!cmsg.is_null());
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(fds_bytes as _) as _;
            std::ptr::copy_nonoverlapping(
                fds.as_ptr().cast::<u8>(),
                libc::CMSG_DATA(cmsg),
                fds_bytes,
            );
            assert!(libc::sendmsg(sock_fd, &msg, 0) > 0);
        }
    }

    fn os_pipe_pair() -> (OwnedFd, OwnedFd) {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: Valid 2-element fd array for `pipe2`.
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        // SAFETY: Newly opened pipe fds.
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
    }
}
