//! `SCM_RIGHTS` Unix domain socket file-descriptor passing for container PTY and `host-exec` stdio.

use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use crate::error::{SysError, SysResult};

const MAX_SCM_FDS: usize = 8;

#[repr(C)]
struct CmsgBuffer {
    _align: [libc::cmsghdr; 0],
    buf: [u8; 128],
}

impl CmsgBuffer {
    fn new() -> Self {
        Self {
            _align: [],
            buf: [0u8; 128],
        }
    }
}

/// Sends a single file descriptor over a connected `AF_UNIX` socket via `SCM_RIGHTS`.
pub fn send_fd(sock_fd: RawFd, fd: RawFd) -> SysResult<()> {
    send_fds(sock_fd, &[fd])
}

/// Sends up to 8 file descriptors over a connected `AF_UNIX` socket via `SCM_RIGHTS`.
pub fn send_fds(sock_fd: RawFd, fds: &[RawFd]) -> SysResult<()> {
    if fds.is_empty() || fds.len() > MAX_SCM_FDS {
        return Err(SysError::InvalidArgument {
            op: "send_fds",
            detail: format!("fd count {} out of range 1..={MAX_SCM_FDS}", fds.len()),
        });
    }

    let payload_len = std::mem::size_of_val(fds);
    // SAFETY: `CMSG_SPACE` has no side effects and computes aligned ancillary buffer size.
    let space = unsafe { libc::CMSG_SPACE(payload_len as libc::c_uint) } as usize;
    let mut cmsg_storage = CmsgBuffer::new();
    if space > cmsg_storage.buf.len() {
        return Err(SysError::InvalidArgument {
            op: "send_fds",
            detail: "ancillary buffer too small".to_owned(),
        });
    }

    let mut data_byte = [0x53_u8; 1];
    let mut iov = libc::iovec {
        iov_base: data_byte.as_mut_ptr().cast::<libc::c_void>(),
        iov_len: data_byte.len(),
    };

    // SAFETY: `msghdr` is a plain C struct safe to zero-initialize before populating pointers.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_storage.buf.as_mut_ptr().cast::<libc::c_void>();
    msg.msg_controllen = space as _;

    // SAFETY: `msg_control` is aligned via `CmsgBuffer` and has `space` bytes available.
    let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    if cmsg.is_null() {
        return Err(SysError::InvalidArgument {
            op: "send_fds",
            detail: "CMSG_FIRSTHDR returned null".to_owned(),
        });
    }
    // SAFETY: `cmsg` points into `cmsg_storage` with capacity >= `CMSG_SPACE(payload_len)`.
    unsafe {
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(payload_len as libc::c_uint) as _;
        let dst = libc::CMSG_DATA(cmsg);
        std::ptr::copy_nonoverlapping(fds.as_ptr().cast::<u8>(), dst, payload_len);
    }

    loop {
        // SAFETY: `msg` and `iov` point to valid stack buffers for the duration of `sendmsg`.
        let rc = unsafe { libc::sendmsg(sock_fd, &msg, 0) };
        if rc >= 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return Err(SysError::Io {
            op: "sendmsg(SCM_RIGHTS)",
            source: err,
        });
    }
}

/// Receives a single file descriptor (`FD_CLOEXEC` set) from a connected `AF_UNIX` socket via `SCM_RIGHTS`.
pub fn recv_fd(sock_fd: RawFd) -> SysResult<OwnedFd> {
    let mut fds = recv_fds(sock_fd, 1)?;
    fds.pop().ok_or_else(|| SysError::InvalidArgument {
        op: "recv_fd",
        detail: "peer message contained no SCM_RIGHTS file descriptor".to_owned(),
    })
}

/// Receives up to `max_fds` file descriptors (`FD_CLOEXEC` set) via `SCM_RIGHTS`.
pub fn recv_fds(sock_fd: RawFd, max_fds: usize) -> SysResult<Vec<OwnedFd>> {
    if max_fds == 0 || max_fds > MAX_SCM_FDS {
        return Err(SysError::InvalidArgument {
            op: "recv_fds",
            detail: format!("max_fds {max_fds} out of range 1..={MAX_SCM_FDS}"),
        });
    }

    let mut cmsg_storage = CmsgBuffer::new();
    let mut data_byte = [0_u8; 1];
    let mut iov = libc::iovec {
        iov_base: data_byte.as_mut_ptr().cast::<libc::c_void>(),
        iov_len: data_byte.len(),
    };

    // SAFETY: `msghdr` is a plain C struct safe to zero-initialize before populating pointers.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_storage.buf.as_mut_ptr().cast::<libc::c_void>();
    msg.msg_controllen = cmsg_storage.buf.len() as _;

    let received_bytes = loop {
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
            op: "recvmsg(SCM_RIGHTS)",
            source: err,
        });
    };

    if received_bytes == 0 {
        return Err(SysError::Io {
            op: "recvmsg(SCM_RIGHTS)",
            source: io::Error::from(io::ErrorKind::UnexpectedEof),
        });
    }

    let mut out = Vec::new();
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
            if cmsg_len >= hdr_len {
                let data_bytes = cmsg_len - hdr_len;
                let count = (data_bytes / size_of::<RawFd>()).min(max_fds - out.len());
                // SAFETY: `CMSG_DATA(cmsg)` points to `count` kernel-allocated `RawFd` values.
                let data_ptr = unsafe { libc::CMSG_DATA(cmsg) };
                for idx in 0..count {
                    // SAFETY: `data_ptr.add(idx * size_of::<RawFd>())` is within `cmsg_len`.
                    let fd = unsafe {
                        std::ptr::read_unaligned(
                            data_ptr.add(idx * size_of::<RawFd>()).cast::<RawFd>(),
                        )
                    };
                    // SAFETY: `fd` was newly created in this process by `SCM_RIGHTS`.
                    out.push(unsafe { OwnedFd::from_raw_fd(fd) });
                }
            }
        }
        // SAFETY: Advances to the next valid ancillary header inside `msg`.
        cmsg = unsafe { libc::CMSG_NXTHDR(&msg, cmsg) };
    }

    if out.is_empty() {
        return Err(SysError::InvalidArgument {
            op: "recv_fds",
            detail: "peer message contained no SCM_RIGHTS descriptors".to_owned(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    use super::*;

    #[test]
    fn passes_single_and_multiple_fds_over_unix_socketpair() {
        let (sock_a, sock_b) = UnixStream::pair().expect("unix stream pair");
        let (mut pipe_r, pipe_w) = UnixStream::pair().expect("pipe stream pair");

        send_fd(sock_a.as_raw_fd(), pipe_w.as_raw_fd()).expect("send_fd");
        drop(pipe_w);

        let received = recv_fd(sock_b.as_raw_fd()).expect("recv_fd");
        let mut recv_stream = UnixStream::from(received);
        recv_stream
            .write_all(b"scm-ok")
            .expect("write via passed fd");

        let mut buf = [0u8; 6];
        pipe_r
            .read_exact(&mut buf)
            .expect("read from original peer");
        assert_eq!(&buf, b"scm-ok");

        let (p1, _p2) = UnixStream::pair().expect("pair 1");
        let (p3, _p4) = UnixStream::pair().expect("pair 2");
        send_fds(sock_a.as_raw_fd(), &[p1.as_raw_fd(), p3.as_raw_fd()]).expect("send_fds");
        let many = recv_fds(sock_b.as_raw_fd(), 4).expect("recv_fds");
        assert_eq!(many.len(), 2);
    }
}
