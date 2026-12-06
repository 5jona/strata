//! Synchronous `strata-debug host-exec` Unix socket client with `SCM_RIGHTS` stdio forwarding.

use std::io::{BufRead, BufReader, ErrorKind};
use std::mem::zeroed;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;

use serde::Deserialize;
use strata_protocol_compat::HostExecRequest;

mod strata_protocol_compat {
    use serde::Serialize;

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub(super) struct HostExecRequest<'a> {
        pub(super) cmd: &'a str,
        pub(super) args: &'a [String],
        pub(super) cwd: Option<&'a str>,
        pub(super) env: &'a [String],
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostExecResponse {
    exit_code: i32,
    #[serde(default)]
    error: Option<String>,
}

const SKIP_ENV_PREFIXES: &[&str] = &["XDG_", "LD_"];
const SKIP_ENV_KEYS: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "BASH_ENV", "PWD", "OLDPWD", "SHLVL",
];

#[repr(C)]
struct CmsgBuffer {
    _align: [libc::cmsghdr; 0],
    buf: [u8; 64],
}

/// Connects to `socket_path`, sends JSON request header + `SCM_RIGHTS` `[0, 1, 2]`,
/// awaits `{"exitCode":...}\n`, and returns the host process exit code.
pub(crate) fn run(socket_path: &str, cmd_args: &[String]) -> i32 {
    let Some((cmd, args)) = cmd_args.split_first() else {
        eprintln!("strata-debug host-exec: command must not be empty");
        return 2;
    };

    let stream = match UnixStream::connect(socket_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("strata-debug host-exec: connect '{socket_path}' failed: {err}");
            return 127;
        }
    };

    let cwd_buf = std::env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let env_list = collect_forwarded_env();
    let req = HostExecRequest {
        cmd,
        args,
        cwd: cwd_buf.as_deref(),
        env: &env_list,
    };

    let mut header = match serde_json::to_vec(&req) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("strata-debug host-exec: serialize header failed: {err}");
            return 1;
        }
    };
    header.push(b'\n');

    if let Err(err) = send_header_with_fds(stream.as_raw_fd(), &header, &[0, 1, 2]) {
        eprintln!("strata-debug host-exec: send request failed: {err}");
        return 127;
    }

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => {
            eprintln!("strata-debug host-exec: bridge closed connection without result");
            127
        }
        Ok(_) => match serde_json::from_str::<HostExecResponse>(line.trim()) {
            Ok(resp) => {
                if let Some(err) = resp.error
                    && !err.is_empty()
                {
                    eprintln!("strata-debug host-exec: {err}");
                }
                resp.exit_code
            }
            Err(err) => {
                eprintln!("strata-debug host-exec: invalid bridge response: {err}");
                1
            }
        },
        Err(err) => {
            eprintln!("strata-debug host-exec: read bridge response failed: {err}");
            1
        }
    }
}

fn collect_forwarded_env() -> Vec<String> {
    std::env::vars()
        .filter(|(k, v)| {
            !v.contains('\n')
                && !SKIP_ENV_KEYS.contains(&k.as_str())
                && !SKIP_ENV_PREFIXES.iter().any(|p| k.starts_with(p))
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect()
}

fn send_header_with_fds(sock_fd: RawFd, header: &[u8], fds: &[RawFd]) -> std::io::Result<()> {
    let payload_len = std::mem::size_of_val(fds);
    // SAFETY: `CMSG_SPACE` computes aligned ancillary size without side effects.
    let space = unsafe { libc::CMSG_SPACE(payload_len as libc::c_uint) } as usize;
    let mut cmsg_storage = CmsgBuffer {
        _align: [],
        buf: [0u8; 64],
    };
    if space > cmsg_storage.buf.len() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "ancillary buffer too small",
        ));
    }

    let first_len = header.len().min(32 * 1024);
    let mut sent = send_msg_chunk(
        sock_fd,
        &header[..first_len],
        Some((fds, &mut cmsg_storage, space)),
    )?;
    while sent < header.len() {
        let n = send_msg_chunk(sock_fd, &header[sent..], None)?;
        if n == 0 {
            return Err(std::io::Error::from(ErrorKind::WriteZero));
        }
        sent += n;
    }
    Ok(())
}

fn send_msg_chunk(
    sock_fd: RawFd,
    data: &[u8],
    ancillary: Option<(&[RawFd], &mut CmsgBuffer, usize)>,
) -> std::io::Result<usize> {
    let mut iov = libc::iovec {
        iov_base: data.as_ptr().cast::<libc::c_void>().cast_mut(),
        iov_len: data.len(),
    };
    // SAFETY: `msghdr` is a plain C struct safe to zero-initialize.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;

    if let Some((fds, storage, space)) = ancillary {
        msg.msg_control = storage.buf.as_mut_ptr().cast::<libc::c_void>();
        msg.msg_controllen = space as _;
        // SAFETY: `msg_control` is aligned and has `space` bytes available.
        let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
        if cmsg.is_null() {
            return Err(std::io::Error::new(
                ErrorKind::InvalidInput,
                "CMSG_FIRSTHDR null",
            ));
        }
        let payload_len = std::mem::size_of_val(fds);
        // SAFETY: `cmsg` points into `storage.buf` with capacity >= `CMSG_SPACE(payload_len)`.
        unsafe {
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(payload_len as libc::c_uint) as _;
            let dst = libc::CMSG_DATA(cmsg);
            std::ptr::copy_nonoverlapping(fds.as_ptr().cast::<u8>(), dst, payload_len);
        }
    }

    loop {
        // SAFETY: `msg` and `iov` reference live stack buffers across `sendmsg`.
        let rc = unsafe { libc::sendmsg(sock_fd, &msg, 0) };
        if rc >= 0 {
            return Ok(rc as usize);
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    #[test]
    fn host_exec_client_roundtrips_json_header_and_scm_rights() {
        let dir = std::env::temp_dir().join(format!("strata-dbg-he-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let sock_path = dir.join("host-exec.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind");

        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 4096];
            let mut cmsg_buf = [0u8; 128];
            let mut iov = libc::iovec {
                iov_base: buf.as_mut_ptr().cast(),
                iov_len: buf.len(),
            };
            // SAFETY: `msghdr` is a plain C struct safe to zero-initialize.
            let mut msg: libc::msghdr = unsafe { zeroed() };
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = cmsg_buf.as_mut_ptr().cast();
            msg.msg_controllen = cmsg_buf.len() as _;
            // SAFETY: `conn` is a connected socket and `msg` points to stack buffers.
            let n = unsafe { libc::recvmsg(conn.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) };
            assert!(n > 0);
            let header = std::str::from_utf8(&buf[..n as usize]).expect("utf8");
            assert!(header.contains("\"cmd\":\"/system/bin/getprop\""));
            // SAFETY: `msg` was populated by `recvmsg` and `cmsg_buf` is live.
            let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
            assert!(!cmsg.is_null());
            conn.write_all(b"{\"exitCode\":0}\n").expect("write resp");
        });

        let rc = run(
            sock_path.to_str().expect("sock str"),
            &[
                "/system/bin/getprop".to_owned(),
                "ro.build.version.release".to_owned(),
            ],
        );
        assert_eq!(rc, 0);
        server.join().expect("join");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_host_exec_cli_with_socket_and_double_dash() {
        use clap::Parser;
        let parsed = crate::cli::Cli::try_parse_from([
            "strata-debug",
            "host-exec",
            "--socket",
            "/tmp/custom.sock",
            "--",
            "/system/bin/ls",
            "-la",
        ])
        .expect("parse host-exec cli");
        match parsed.cmd {
            crate::cli::Command::HostExec { socket, cmd } => {
                assert_eq!(socket, "/tmp/custom.sock");
                assert_eq!(cmd, vec!["/system/bin/ls", "-la"]);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
}
