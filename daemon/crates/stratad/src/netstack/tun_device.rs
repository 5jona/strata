//! `smoltcp::phy::Device` adapter and non-blocking `tun_fd` batch RX/TX helpers.

use std::collections::VecDeque;
use std::io;
use std::os::fd::RawFd;

use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::time::Instant;

pub(super) const TUN_MTU: usize = 1500;
const MAX_RX_PACKET_BYTES: usize = 65_536;

/// In-memory RX/TX packet queue implementing `smoltcp::phy::Device` for `Medium::Ip`.
#[derive(Debug)]
pub(super) struct TunPhyDevice {
    rx_queue: VecDeque<Vec<u8>>,
    pub(super) tx_queue: VecDeque<Vec<u8>>,
    mtu: usize,
}

impl TunPhyDevice {
    #[must_use]
    pub(super) fn new(mtu: usize) -> Self {
        Self {
            rx_queue: VecDeque::with_capacity(64),
            tx_queue: VecDeque::with_capacity(64),
            mtu,
        }
    }

    pub(super) fn push_rx(&mut self, pkt: Vec<u8>) {
        self.rx_queue.push_back(pkt);
    }

    pub(super) fn push_tx(&mut self, pkt: Vec<u8>) {
        self.tx_queue.push_back(pkt);
    }

    pub(super) fn has_rx(&self) -> bool {
        !self.rx_queue.is_empty()
    }
}

pub(super) struct TunRxToken(Vec<u8>);

impl RxToken for TunRxToken {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.0)
    }
}

pub(super) struct TunTxToken<'a>(&'a mut VecDeque<Vec<u8>>);

impl TxToken for TunTxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = vec![0_u8; len];
        let res = f(&mut buf);
        self.0.push_back(buf);
        res
    }
}

impl Device for TunPhyDevice {
    type RxToken<'a> = TunRxToken;
    type TxToken<'a> = TunTxToken<'a>;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let pkt = self.rx_queue.pop_front()?;
        Some((TunRxToken(pkt), TunTxToken(&mut self.tx_queue)))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        Some(TunTxToken(&mut self.tx_queue))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps.max_burst_size = Some(64);
        caps
    }
}

/// Drains up to `max_batch` IP packets from non-blocking `tun_fd`.
/// Returns `Ok(true)` when `EAGAIN`/`EWOULDBLOCK` was observed (readiness exhausted).
pub(super) fn read_tun_packets(
    fd: RawFd,
    out: &mut Vec<Vec<u8>>,
    max_batch: usize,
) -> io::Result<bool> {
    let mut buf = vec![0_u8; MAX_RX_PACKET_BYTES];
    for _ in 0..max_batch {
        // SAFETY: `buf` is a writable stack-owned Vec buffer of `MAX_RX_PACKET_BYTES`.
        let rc = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if rc > 0 {
            let len = rc as usize;
            if len >= 20 {
                out.push(buf[..len].to_vec());
            }
            continue;
        }
        if rc == 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EAGAIN) => return Ok(true),
            _ => return Err(err),
        }
    }
    Ok(false)
}

/// Writes queued IP packets to non-blocking `tun_fd`.
/// Returns `Ok(true)` when `tx_queue` is empty, or `Ok(false)` on `EAGAIN`/`EWOULDBLOCK`.
pub(super) fn write_tun_packets(fd: RawFd, tx_queue: &mut VecDeque<Vec<u8>>) -> io::Result<bool> {
    while let Some(pkt) = tx_queue.front() {
        // SAFETY: `pkt` slice points to valid readable memory for `pkt.len()` bytes.
        let rc = unsafe { libc::write(fd, pkt.as_ptr().cast(), pkt.len()) };
        if rc >= 0 {
            tx_queue.pop_front();
            continue;
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EAGAIN) => return Ok(false),
            Some(libc::EINVAL | libc::EMSGSIZE) => {
                // Drop malformed/oversized single frame instead of wedging the TX queue.
                tx_queue.pop_front();
            }
            _ => return Err(err),
        }
    }
    Ok(true)
}
