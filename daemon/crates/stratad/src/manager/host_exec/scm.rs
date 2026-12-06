//! `SCM_RIGHTS` + JSON header Unix domain socket framing for `host-exec` bridge.

use std::io::ErrorKind;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use serde::Deserialize;

const MAX_HEADER_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct HostExecHeader {
    pub(super) cmd: String,
    #[serde(default)]
    pub(super) args: Vec<String>,
    #[serde(default)]
    pub(super) cwd: Option<String>,
    #[serde(default)]
    pub(super) env: Vec<String>,
}

pub(super) fn read_header_and_fds(
    sock_fd: RawFd,
) -> Result<(HostExecHeader, Vec<OwnedFd>), String> {
    let mut bytes = Vec::with_capacity(512);
    let mut fds = Vec::new();
    let mut chunk = [0_u8; 4096];

    loop {
        let (n, mut new_fds) = recv_msg_with_fds(sock_fd, &mut chunk)?;
        fds.append(&mut new_fds);
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
        if bytes.len() > MAX_HEADER_BYTES {
            return Err("host-exec header exceeds 64 KiB limit".to_owned());
        }
        if bytes.contains(&b'\n') {
            break;
        }
    }

    let line = bytes
        .split(|&b| b == b'\n')
        .next()
        .ok_or_else(|| "empty host-exec request".to_owned())?;
    let header: HostExecHeader =
        serde_json::from_slice(line).map_err(|e| format!("invalid host-exec JSON: {e}"))?;

    if fds.len() < 3 {
        return Err("host-exec request missing SCM_RIGHTS stdio descriptors".to_owned());
    }

    Ok((header, fds))
}

fn recv_msg_with_fds(sock_fd: RawFd, buf: &mut [u8]) -> Result<(usize, Vec<OwnedFd>), String> {
    let mut cmsg_buf = [0_u8; 128];
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast::<libc::c_void>(),
        iov_len: buf.len(),
    };
    // SAFETY: `msghdr` is plain C struct safe to zero-initialize.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast::<libc::c_void>();
    msg.msg_controllen = cmsg_buf.len() as _;

    let received = loop {
        // SAFETY: `msg` points to valid stack buffers for `recvmsg(MSG_CMSG_CLOEXEC)`.
        let rc = unsafe { libc::recvmsg(sock_fd, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if rc >= 0 {
            break rc as usize;
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != ErrorKind::Interrupted {
            return Err(format!("recvmsg: {err}"));
        }
    };

    let mut fds = Vec::new();
    // SAFETY: `msg` was populated by `recvmsg` and `cmsg_buf` is live.
    let mut cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    while !cmsg.is_null() {
        // SAFETY: `cmsg` is within `msg_control` bounds.
        let (level, kind, cmsg_len) = unsafe {
            (
                (*cmsg).cmsg_level,
                (*cmsg).cmsg_type,
                (*cmsg).cmsg_len as usize,
            )
        };
        if level == libc::SOL_SOCKET && kind == libc::SCM_RIGHTS {
            // SAFETY: `CMSG_LEN(0)` computes header offset safely.
            let hdr_len = unsafe { libc::CMSG_LEN(0) } as usize;
            if cmsg_len >= hdr_len {
                let count = (cmsg_len - hdr_len) / std::mem::size_of::<RawFd>();
                // SAFETY: `CMSG_DATA` points to `count` kernel-allocated `RawFd` values.
                let data_ptr = unsafe { libc::CMSG_DATA(cmsg) };
                for idx in 0..count {
                    // SAFETY: `idx` is bounded by `cmsg_len`.
                    let fd = unsafe {
                        std::ptr::read_unaligned(
                            data_ptr
                                .add(idx * std::mem::size_of::<RawFd>())
                                .cast::<RawFd>(),
                        )
                    };
                    // SAFETY: `fd` is newly received via `SCM_RIGHTS`.
                    fds.push(unsafe { OwnedFd::from_raw_fd(fd) });
                }
            }
        }
        // SAFETY: Advances to next ancillary header inside `msg`.
        cmsg = unsafe { libc::CMSG_NXTHDR(&msg, cmsg) };
    }

    Ok((received, fds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    #[test]
    fn rejects_header_without_scm_rights_fds() {
        let (sock_a, mut sock_b) = UnixStream::pair().expect("pair");
        sock_b
            .write_all(b"{\"cmd\":\"/bin/true\",\"args\":[],\"env\":[]}\n")
            .expect("write");
        drop(sock_b);

        let err = read_header_and_fds(sock_a.as_raw_fd()).expect_err("must fail without fds");
        assert!(err.contains("SCM_RIGHTS"), "unexpected err: {err}");
    }

    #[test]
    fn rejects_oversized_header_with_newline() {
        let (sock_a, mut sock_b) = UnixStream::pair().expect("pair");
        let writer = std::thread::spawn(move || {
            let mut payload = vec![b'a'; MAX_HEADER_BYTES + 16];
            payload.push(b'\n');
            let _ = sock_b.write_all(&payload);
        });

        let err = read_header_and_fds(sock_a.as_raw_fd()).expect_err("must reject >64KiB header");
        assert!(err.contains("64 KiB"), "unexpected err: {err}");
        writer.join().expect("join writer");
    }
}
