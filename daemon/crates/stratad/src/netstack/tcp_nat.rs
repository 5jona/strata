//! `smoltcp` `any_ip` TCP engine bridging container TCP connections to host `uid=0` `TcpStream`s.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use smoltcp::iface::{Config, Interface, SocketSet};
use smoltcp::socket::tcp::{self, State as TcpState};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

use crate::netstack::ipv4::{CONTAINER_IPV4, GATEWAY_IPV4, TcpInfo};
use crate::netstack::tcp_pump::{
    TCP_CHUNK_BYTES, TcpBridge, new_tcp_socket, pump_bridge_socket, pump_host_stream,
    run_outbound_host_task,
};
use crate::netstack::tun_device::TunPhyDevice;

const MAX_TCP_SOCKETS: usize = 512;
const CHANNEL_CAP: usize = 32;

/// Inbound host TCP connection accepted by `inbound.rs` targeting `10.200.0.2:<target_port>`.
#[derive(Debug)]
pub(super) struct InboundTcpConn {
    pub(super) stream: TcpStream,
    pub(super) target_port: u16,
}

/// Drives `smoltcp` `Interface` + `SocketSet` for both outbound and inbound TCP connections.
pub(super) struct TcpNatEngine {
    pub(super) iface: Interface,
    pub(super) sockets: SocketSet<'static>,
    bridges: Vec<TcpBridge>,
    wake_tx: mpsc::Sender<()>,
    next_vport: u16,
}

impl std::fmt::Debug for TcpNatEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TcpNatEngine")
            .field("active_bridges", &self.bridges.len())
            .finish()
    }
}

impl TcpNatEngine {
    #[must_use]
    pub(super) fn new(
        device: &mut TunPhyDevice,
        now: SmolInstant,
        wake_tx: mpsc::Sender<()>,
    ) -> Self {
        let mut cfg = Config::new(HardwareAddress::Ip);
        cfg.random_seed = 0x5354_5241_5441_0001;
        let mut iface = Interface::new(cfg, device, now);
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(GATEWAY_IPV4), 24));
        });
        iface.set_any_ip(true);
        let _ = iface.routes_mut().add_default_ipv4_route(GATEWAY_IPV4);

        Self {
            iface,
            sockets: SocketSet::new(Vec::new()),
            bridges: Vec::new(),
            wake_tx,
            next_vport: 40_000,
        }
    }

    /// Creates a `smoltcp` listening socket and host `TcpStream` bridge on a new container `SYN`.
    pub(super) fn handle_container_syn(
        &mut self,
        src_ip: Ipv4Addr,
        dst_ip: Ipv4Addr,
        tcp: TcpInfo,
        dns_upstream: Ipv4Addr,
    ) {
        if !tcp.is_syn_only() || src_ip != CONTAINER_IPV4 || tcp.src_port == 0 || tcp.dst_port == 0
        {
            return;
        }
        let remote_v4 = src_ip;
        let local_v4 = dst_ip;
        let key = (remote_v4, tcp.src_port, local_v4, tcp.dst_port);

        let already_active = self.bridges.iter().any(|b| {
            b.tuple_key == key
                && self.sockets.get::<tcp::Socket<'_>>(b.handle).state() != TcpState::Closed
        });
        if already_active || self.bridges.len() >= MAX_TCP_SOCKETS {
            return;
        }

        let mut sock = new_tcp_socket();
        if sock
            .listen((IpAddress::Ipv4(local_v4), tcp.dst_port))
            .is_err()
        {
            return;
        }
        let handle = self.sockets.add(sock);
        let (from_host_tx, from_host_rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);
        let (to_host_tx, to_host_rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);
        let (host_abort_tx, host_abort_rx) = watch::channel(false);
        let aborted_by_host = Arc::new(AtomicBool::new(false));

        let target_ip = if dst_ip == GATEWAY_IPV4 && tcp.dst_port == 53 {
            dns_upstream
        } else {
            dst_ip
        };
        let target_addr = SocketAddr::V4(SocketAddrV4::new(target_ip, tcp.dst_port));
        tokio::spawn(run_outbound_host_task(
            target_addr,
            from_host_tx,
            to_host_rx,
            host_abort_rx,
            Arc::clone(&aborted_by_host),
            self.wake_tx.clone(),
        ));

        self.bridges.push(TcpBridge::new(
            handle,
            key,
            from_host_rx,
            to_host_tx,
            host_abort_tx,
            aborted_by_host,
        ));
    }

    /// Initiates an outbound `smoltcp` connection to `10.200.0.2:<target_port>` for an accepted host socket.
    pub(super) fn accept_inbound(&mut self, conn: InboundTcpConn) {
        if self.bridges.len() >= MAX_TCP_SOCKETS || conn.target_port == 0 {
            return;
        }
        let Some(vport) = self.allocate_vport(conn.target_port) else {
            return;
        };
        let local_v4 = GATEWAY_IPV4;
        let remote_v4 = CONTAINER_IPV4;

        let mut sock = new_tcp_socket();
        if sock
            .connect(
                self.iface.context(),
                (IpAddress::Ipv4(remote_v4), conn.target_port),
                (IpAddress::Ipv4(local_v4), vport),
            )
            .is_err()
        {
            return;
        }
        let handle = self.sockets.add(sock);
        let (from_host_tx, from_host_rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);
        let (to_host_tx, to_host_rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAP);
        let (host_abort_tx, host_abort_rx) = watch::channel(false);
        let aborted_by_host = Arc::new(AtomicBool::new(false));

        tokio::spawn(pump_host_stream(
            conn.stream,
            from_host_tx,
            to_host_rx,
            host_abort_rx,
            Arc::clone(&aborted_by_host),
            self.wake_tx.clone(),
        ));

        self.bridges.push(TcpBridge::new(
            handle,
            (remote_v4, conn.target_port, local_v4, vport),
            from_host_rx,
            to_host_tx,
            host_abort_tx,
            aborted_by_host,
        ));
    }

    /// Polls `smoltcp`, exchanges RX/TX payloads with host tasks, and reaps closed sockets.
    pub(super) fn poll_and_pump(&mut self, now: SmolInstant, device: &mut TunPhyDevice) {
        self.iface.poll(now, device, &mut self.sockets);

        let mut idx = 0;
        let mut buf = [0_u8; TCP_CHUNK_BYTES];
        while idx < self.bridges.len() {
            let remove = {
                let bridge = &mut self.bridges[idx];
                let sock = self.sockets.get_mut::<tcp::Socket<'_>>(bridge.handle);
                pump_bridge_socket(bridge, sock, &mut buf)
            };
            if remove {
                let bridge = self.bridges.swap_remove(idx);
                let _ = bridge.host_abort_tx.send(true);
                self.sockets.remove(bridge.handle);
            } else {
                idx += 1;
            }
        }
        self.iface.poll(now, device, &mut self.sockets);
    }

    fn allocate_vport(&mut self, target_port: u16) -> Option<u16> {
        let local_v4 = GATEWAY_IPV4;
        let remote_v4 = CONTAINER_IPV4;
        for _ in 0..25_000 {
            let cand = self.next_vport;
            self.next_vport = if self.next_vport >= 64_999 {
                40_000
            } else {
                self.next_vport + 1
            };
            let in_use = self
                .bridges
                .iter()
                .any(|b| b.tuple_key == (remote_v4, target_port, local_v4, cand));
            if !in_use {
                return Some(cand);
            }
        }
        None
    }
}
