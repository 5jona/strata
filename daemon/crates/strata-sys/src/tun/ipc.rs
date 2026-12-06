//! `SCM_RIGHTS` socketpair IPC helpers for passing `(ns_pid, Option<OwnedFd>)` from stage-2 `__init` to `stratad`.

use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use crate::error::{SysError, SysResult};

#[repr(C)]
struct CmsgBuffer {
    _align: [libc::cmsghdr; 0],
    buf: [u8; 64],
}

impl CmsgBuffer {
    fn new() -> Self {
        Self {
            _align: [],
            buf: [0u8; 64],
        }
    }
}

/// Sends `(pid, optional_fd)` over a connected `AF_UNIX` stream socket via `SCM_RIGHTS`.
pub fn send_pid_and_optional_fd(sock_fd: RawFd, pid: u32, fd: Option<RawFd>) -> SysResult<()> {
    let pid_bytes = pid.to_le_bytes();
    let mut payload = [
        u8::from(fd.is_some()),
        pid_bytes[0],
        pid_bytes[1],
        pid_bytes[2],
        pid_bytes[3],
    ];
    let mut iov = libc::iovec {
        iov_base: payload.as_mut_ptr().cast::<libc::c_void>(),
        iov_len: payload.len(),
    };

    let mut cmsg_storage = CmsgBuffer::new();
    // SAFETY: `msghdr` is a plain C struct safe to zero-initialize before populating pointers.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;

    if let Some(raw_fd) = fd {
        let fd_size = size_of::<RawFd>();
        // SAFETY: `CMSG_SPACE` has no side effects and computes aligned ancillary buffer size.
        let space = unsafe { libc::CMSG_SPACE(fd_size as libc::c_uint) } as usize;
        if space > cmsg_storage.buf.len() {
            return Err(SysError::InvalidArgument {
                op: "send_pid_and_optional_fd",
                detail: "ancillary buffer too small".to_owned(),
            });
        }
        msg.msg_control = cmsg_storage.buf.as_mut_ptr().cast::<libc::c_void>();
        msg.msg_controllen = space as _;

        // SAFETY: `msg_control` is aligned via `CmsgBuffer` and has `space` bytes available.
        let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
        if cmsg.is_null() {
            return Err(SysError::InvalidArgument {
                op: "send_pid_and_optional_fd",
                detail: "CMSG_FIRSTHDR returned null".to_owned(),
            });
        }
        // SAFETY: `cmsg` points into `cmsg_storage` with capacity >= `CMSG_SPACE(fd_size)`.
        unsafe {
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(fd_size as libc::c_uint) as _;
            std::ptr::copy_nonoverlapping(
                (&raw_fd as *const RawFd).cast::<u8>(),
                libc::CMSG_DATA(cmsg),
                fd_size,
            );
        }
    }

    loop {
        // SAFETY: `msg`, `iov`, and `cmsg_storage` remain valid across `sendmsg`.
        let rc = unsafe { libc::sendmsg(sock_fd, &msg, 0) };
        if rc >= 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(SysError::Io {
            op: "sendmsg(pid+optional_fd)",
            source: err,
        });
    }
}

/// Receives `(pid, Option<OwnedFd>)` (`FD_CLOEXEC` set) from a connected `AF_UNIX` stream socket.
pub fn recv_pid_and_optional_fd(sock_fd: RawFd) -> SysResult<(u32, Option<OwnedFd>)> {
    let mut payload = [0_u8; 5];
    let mut iov = libc::iovec {
        iov_base: payload.as_mut_ptr().cast::<libc::c_void>(),
        iov_len: payload.len(),
    };
    let mut cmsg_storage = CmsgBuffer::new();

    // SAFETY: `msghdr` is a plain C struct safe to zero-initialize before populating pointers.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_storage.buf.as_mut_ptr().cast::<libc::c_void>();
    msg.msg_controllen = cmsg_storage.buf.len() as _;

    let received = loop {
        // SAFETY: `msg`, `iov`, and `cmsg_storage` are valid mutable buffers for `recvmsg`.
        let rc = unsafe { libc::recvmsg(sock_fd, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if rc >= 0 {
            break rc;
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(SysError::Io {
            op: "recvmsg(pid+optional_fd)",
            source: err,
        });
    };

    if received == 0 {
        return Err(SysError::Io {
            op: "recvmsg(pid+optional_fd)",
            source: io::Error::from(io::ErrorKind::UnexpectedEof),
        });
    }
    if received != 5 {
        return Err(SysError::InvalidArgument {
            op: "recv_pid_and_optional_fd",
            detail: format!("expected 5-byte header, received {received}"),
        });
    }

    let has_fd = payload[0] != 0;
    let pid = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]);

    let mut received_fd: Option<OwnedFd> = None;
    // SAFETY: `msg` was populated by `recvmsg` and `cmsg_storage` remains alive.
    let mut cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    while !cmsg.is_null() {
        // SAFETY: `cmsg` is a valid header inside `msg.msg_control` bounded by `msg_controllen`.
        let (level, kind, cmsg_len) = unsafe {
            (
                (*cmsg).cmsg_level,
                (*cmsg).cmsg_type,
                (*cmsg).cmsg_len as usize,
            )
        };
        if level == libc::SOL_SOCKET && kind == libc::SCM_RIGHTS {
            // SAFETY: `CMSG_LEN(0)` computes the header offset safely.
            let hdr_len = unsafe { libc::CMSG_LEN(0) } as usize;
            if cmsg_len >= hdr_len + size_of::<RawFd>() {
                // SAFETY: `CMSG_DATA(cmsg)` holds at least one kernel-allocated `RawFd`.
                let fd = unsafe { std::ptr::read_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>()) };
                // SAFETY: `fd` was newly allocated in this process by `SCM_RIGHTS`.
                let owned = unsafe { OwnedFd::from_raw_fd(fd) };
                if received_fd.is_none() {
                    received_fd = Some(owned);
                }
            }
        }
        // SAFETY: Advances to the next valid ancillary header inside `msg`.
        cmsg = unsafe { libc::CMSG_NXTHDR(&msg, cmsg) };
    }

    if has_fd && received_fd.is_none() {
        return Err(SysError::InvalidArgument {
            op: "recv_pid_and_optional_fd",
            detail: "peer flagged fd=true without attaching SCM_RIGHTS descriptor".to_owned(),
        });
    }

    Ok((pid, received_fd))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    use super::*;

    #[test]
    fn sends_and_receives_pid_with_optional_fd() {
        let (sock_a, sock_b) = UnixStream::pair().expect("unix stream pair");

        let (mut pipe_r, pipe_w) = UnixStream::pair().expect("pipe pair");
        send_pid_and_optional_fd(sock_a.as_raw_fd(), 42_123, Some(pipe_w.as_raw_fd()))
            .expect("send pid with fd");
        drop(pipe_w);

        let (pid, maybe_fd) = recv_pid_and_optional_fd(sock_b.as_raw_fd()).expect("recv pid+fd");
        assert_eq!(pid, 42_123);
        let fd = maybe_fd.expect("expected attached fd");
        let mut s = UnixStream::from(fd);
        s.write_all(b"tun-ipc").expect("write via passed fd");
        let mut buf = [0_u8; 7];
        pipe_r.read_exact(&mut buf).expect("read from peer");
        assert_eq!(&buf, b"tun-ipc");

        send_pid_and_optional_fd(sock_a.as_raw_fd(), 9_876, None).expect("send pid without fd");
        let (pid2, maybe_fd2) =
            recv_pid_and_optional_fd(sock_b.as_raw_fd()).expect("recv pid without fd");
        assert_eq!(pid2, 9_876);
        assert!(maybe_fd2.is_none());
    }
}
