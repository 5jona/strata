//! Host `uid=0` ICMP Echo proxy over `IPPROTO_ICMP` `AsyncFd`.

use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;

use crate::netstack::ipv4::{
    ICMP_ECHO_REPLY, ICMP_ECHO_REQUEST, build_ipv4_icmp_echo, internet_checksum,
};

const MAX_INFLIGHT_ICMP: usize = 32;

struct IcmpSlotGuard(Arc<AtomicUsize>);

impl Drop for IcmpSlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Spawns a bounded non-blocking ICMP Echo proxy task for an external IPv4 ping request.
pub(super) fn spawn_icmp_echo_proxy(
    inflight: &Arc<AtomicUsize>,
    src_ip: Ipv4Addr,
    dst_ip: Ipv4Addr,
    orig_id: u16,
    seq: u16,
    payload: Vec<u8>,
    tx_pkt_tx: mpsc::Sender<Vec<u8>>,
) {
    let prev = inflight.fetch_add(1, Ordering::AcqRel);
    if prev >= MAX_INFLIGHT_ICMP {
        inflight.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    let guard = IcmpSlotGuard(Arc::clone(inflight));
    tokio::spawn(async move {
        let _guard = guard;
        run_icmp_echo_proxy(src_ip, dst_ip, orig_id, seq, &payload, tx_pkt_tx).await;
    });
}

async fn run_icmp_echo_proxy(
    container_ip: Ipv4Addr,
    dst_ip: Ipv4Addr,
    orig_id: u16,
    seq: u16,
    payload: &[u8],
    tx_pkt_tx: mpsc::Sender<Vec<u8>>,
) {
    let Some((fd, is_raw)) = open_nonblocking_icmp_socket() else {
        return;
    };
    // SAFETY: `fd` is an exclusively owned non-blocking ICMP socket descriptor.
    let Ok(async_fd) = (unsafe { AsyncFd::register(fd) }) else {
        return;
    };

    let mut req = vec![0_u8; 8 + payload.len()];
    req[0] = ICMP_ECHO_REQUEST;
    req[4..6].copy_from_slice(&orig_id.to_be_bytes());
    req[6..8].copy_from_slice(&seq.to_be_bytes());
    req[8..].copy_from_slice(payload);
    let csum = internet_checksum(&req);
    req[2..4].copy_from_slice(&csum.to_be_bytes());

    if send_icmp_packet(async_fd.get_ref().as_raw_fd(), dst_ip, &req).is_err() {
        return;
    }

    let mut reply_buf = [0_u8; 2048];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let Ok(ready) = tokio::time::timeout_at(deadline, async_fd.readable()).await else {
            return;
        };
        let Ok(mut guard) = ready else {
            return;
        };
        match recv_icmp_packet(guard.get_inner().as_raw_fd(), &mut reply_buf) {
            Ok(n) => {
                let icmp_slice = if is_raw {
                    let ihl = if n >= 20 && (reply_buf[0] >> 4) == 4 {
                        ((reply_buf[0] & 0x0F) as usize) * 4
                    } else {
                        0
                    };
                    if ihl >= 20 && n >= ihl + 8 {
                        &reply_buf[ihl..n]
                    } else {
                        continue;
                    }
                } else if n >= 8 {
                    &reply_buf[..n]
                } else {
                    continue;
                };
                if icmp_slice[0] == ICMP_ECHO_REPLY && icmp_slice[1] == 0 {
                    let reply_seq = u16::from_be_bytes([icmp_slice[6], icmp_slice[7]]);
                    if let Some(pkt) = build_ipv4_icmp_echo(
                        dst_ip,
                        container_ip,
                        ICMP_ECHO_REPLY,
                        orig_id,
                        reply_seq,
                        &icmp_slice[8..],
                    ) {
                        let _ = tx_pkt_tx.send(pkt).await;
                    }
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                guard.clear_ready();
            }
            Err(_) => return,
        }
    }
}

fn open_nonblocking_icmp_socket() -> Option<(OwnedFd, bool)> {
    // SAFETY: Creates a non-blocking `IPPROTO_ICMP` datagram socket (or raw fallback).
    unsafe {
        let dgram = libc::socket(
            libc::AF_INET,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::IPPROTO_ICMP,
        );
        if dgram >= 0 {
            return Some((OwnedFd::from_raw_fd(dgram), false));
        }
        let raw = libc::socket(
            libc::AF_INET,
            libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::IPPROTO_ICMP,
        );
        if raw >= 0 {
            return Some((OwnedFd::from_raw_fd(raw), true));
        }
    }
    None
}

fn send_icmp_packet(fd: i32, dst: Ipv4Addr, pkt: &[u8]) -> std::io::Result<()> {
    // SAFETY: `sockaddr_in` is a plain C struct safe to zero-initialize.
    let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    addr.sin_family = libc::AF_INET as libc::sa_family_t;
    addr.sin_addr = libc::in_addr {
        s_addr: u32::from(dst).to_be(),
    };
    // SAFETY: `pkt` and `addr` are valid across `sendto`.
    let rc = unsafe {
        libc::sendto(
            fd,
            pkt.as_ptr().cast(),
            pkt.len(),
            0,
            (&addr as *const libc::sockaddr_in).cast(),
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn recv_icmp_packet(fd: i32, buf: &mut [u8]) -> std::io::Result<usize> {
    // SAFETY: `buf` is a writable slice passed to `recv`.
    let rc = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
    if rc < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(rc as usize)
}
