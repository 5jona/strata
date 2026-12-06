//! Host `uid=0` userspace TCP/UDP/ICMP NAT + DNS forwarder + inbound port forwarder over container TUN.

mod icmp;
mod inbound;
mod ipv4;
mod proc_ports;
mod tcp_nat;
mod tcp_pump;
mod tun_device;
mod udp_icmp;

use std::os::fd::{AsRawFd, OwnedFd};
use std::time::{Duration, Instant};

use smoltcp::time::Instant as SmolInstant;
use strata_protocol::ContainerConfig;
use strata_sys::pty;
use tokio::io::unix::AsyncFd;
use tokio::sync::{mpsc, watch};

use self::inbound::spawn_inbound_forwarder;
use self::ipv4::{
    PROTO_ICMP, PROTO_TCP, PROTO_UDP, parse_icmp_echo, parse_ipv4, parse_tcp_header, parse_udp,
};
use self::tcp_nat::{InboundTcpConn, TcpNatEngine};
use self::tun_device::{TUN_MTU, TunPhyDevice, read_tun_packets, write_tun_packets};
use self::udp_icmp::UdpIcmpRouter;

/// Shutdown handle for a running container's userspace netstack task.
#[derive(Debug)]
pub(crate) struct NetStackHandle {
    pub(crate) stop_tx: watch::Sender<bool>,
}

/// Spawns the per-container userspace netstack driving `tun_fd` until stopped.
pub(crate) fn spawn_container_netstack(
    container_id: &str,
    tun_fd: OwnedFd,
    ns_pid: u32,
    cfg: &ContainerConfig,
) -> Result<NetStackHandle, String> {
    pty::set_nonblocking(tun_fd.as_raw_fd())
        .map_err(|e| format!("set tun_fd nonblocking for '{container_id}': {e}"))?;

    // SAFETY: `tun_fd` exclusively owns a non-blocking TUN character device descriptor.
    let async_tun = unsafe { AsyncFd::register(tun_fd) }
        .map_err(|e| format!("register tun_fd AsyncFd for '{container_id}': {e}"))?;

    let (stop_tx, stop_rx) = watch::channel(false);
    let cid = container_id.to_owned();
    let sync_android_dns = cfg.sync_android_dns;
    let dns_servers = cfg.dns_servers.clone();
    let ssh_enabled = cfg.ssh.enabled;
    let ssh_port = cfg.ssh.port;

    tokio::spawn(async move {
        run_netstack_loop(
            &cid,
            async_tun,
            ns_pid,
            sync_android_dns,
            &dns_servers,
            ssh_enabled,
            ssh_port,
            stop_rx,
        )
        .await;
    });

    Ok(NetStackHandle { stop_tx })
}

#[allow(clippy::too_many_arguments)]
async fn run_netstack_loop(
    container_id: &str,
    async_tun: AsyncFd<OwnedFd>,
    ns_pid: u32,
    sync_android_dns: bool,
    dns_servers: &[String],
    ssh_enabled: bool,
    ssh_port: u16,
    mut stop_rx: watch::Receiver<bool>,
) {
    let start_instant = Instant::now();
    let smol_now = |start: Instant| -> SmolInstant {
        SmolInstant::from_millis(start.elapsed().as_millis() as i64)
    };

    let (wake_tx, mut wake_rx) = mpsc::channel::<()>(64);
    let (tx_pkt_tx, mut tx_pkt_rx) = mpsc::channel::<Vec<u8>>(512);
    let (inbound_tx, mut inbound_rx) = mpsc::channel::<InboundTcpConn>(64);

    spawn_inbound_forwarder(ns_pid, ssh_enabled, ssh_port, inbound_tx, stop_rx.clone());

    let mut device = TunPhyDevice::new(TUN_MTU);
    let mut tcp_engine = TcpNatEngine::new(&mut device, smol_now(start_instant), wake_tx);
    let mut udp_icmp = UdpIcmpRouter::new(sync_android_dns, dns_servers, tx_pkt_tx);

    let mut rx_batch = Vec::with_capacity(64);
    let mut next_udp_gc = tokio::time::Instant::now() + Duration::from_secs(5);

    loop {
        if *stop_rx.borrow() {
            break;
        }

        let now = smol_now(start_instant);
        if device.has_rx() {
            tcp_engine.poll_and_pump(now, &mut device);
        }

        // Flush any pending TX frames to `tun_fd` synchronously before parking in `select!`.
        let mut tx_blocked = false;
        if !device.tx_queue.is_empty() {
            match write_tun_packets(async_tun.get_ref().as_raw_fd(), &mut device.tx_queue) {
                Ok(drained) => tx_blocked = !drained,
                Err(err) => {
                    eprintln!("stratad netstack '{container_id}' tun write error: {err}");
                    break;
                }
            }
        }

        let smol_deadline = tcp_engine
            .iface
            .poll_at(now, &tcp_engine.sockets)
            .map(|target| {
                let delta_ms = (target.total_millis() - now.total_millis()).max(0) as u64;
                tokio::time::Instant::now() + Duration::from_millis(delta_ms)
            });
        let sleep_until = smol_deadline.map_or(next_udp_gc, |d| d.min(next_udp_gc));

        tokio::select! {
            _ = wait_stop(&mut stop_rx) => break,
            res = async_tun.readable() => {
                let Ok(mut guard) = res else {
                    break;
                };
                rx_batch.clear();
                match read_tun_packets(guard.get_inner().as_raw_fd(), &mut rx_batch, 64) {
                    Ok(exhausted) => {
                        if exhausted {
                            guard.clear_ready();
                        }
                    }
                    Err(err) => {
                        eprintln!("stratad netstack '{container_id}' tun read error: {err}");
                        break;
                    }
                }
                for pkt in rx_batch.drain(..) {
                    dispatch_rx_packet(&pkt, &mut device, &mut tcp_engine, &mut udp_icmp);
                }
                tcp_engine.poll_and_pump(smol_now(start_instant), &mut device);
            }
            res = async_tun.writable(), if tx_blocked => {
                let Ok(mut guard) = res else {
                    break;
                };
                match write_tun_packets(guard.get_inner().as_raw_fd(), &mut device.tx_queue) {
                    Ok(true) => {}
                    Ok(false) => guard.clear_ready(),
                    Err(err) => {
                        eprintln!("stratad netstack '{container_id}' tun write error: {err}");
                        break;
                    }
                }
            }
            Some(()) = wake_rx.recv() => {
                while wake_rx.try_recv().is_ok() {}
                tcp_engine.poll_and_pump(smol_now(start_instant), &mut device);
            }
            Some(pkt) = tx_pkt_rx.recv() => {
                device.push_tx(pkt);
                while let Ok(more) = tx_pkt_rx.try_recv() {
                    device.push_tx(more);
                }
            }
            Some(conn) = inbound_rx.recv() => {
                tcp_engine.accept_inbound(conn);
                while let Ok(more) = inbound_rx.try_recv() {
                    tcp_engine.accept_inbound(more);
                }
                tcp_engine.poll_and_pump(smol_now(start_instant), &mut device);
            }
            _ = tokio::time::sleep_until(sleep_until) => {
                let tick_now = tokio::time::Instant::now();
                if tick_now >= next_udp_gc {
                    udp_icmp.evict_closed_flows();
                    next_udp_gc = tick_now + Duration::from_secs(5);
                }
                tcp_engine.poll_and_pump(smol_now(start_instant), &mut device);
            }
        }
    }
}

fn dispatch_rx_packet(
    pkt: &[u8],
    device: &mut TunPhyDevice,
    tcp_engine: &mut TcpNatEngine,
    udp_icmp: &mut UdpIcmpRouter,
) {
    let Some(ip) = parse_ipv4(pkt) else {
        return;
    };
    match ip.proto {
        PROTO_TCP => {
            if !ip.is_fragment
                && let Some(tcp_info) = parse_tcp_header(ip.payload)
                && tcp_info.is_syn_only()
            {
                let dns_upstream = udp_icmp.current_dns_upstream();
                tcp_engine.handle_container_syn(ip.src, ip.dst, tcp_info, dns_upstream);
            }
            device.push_rx(pkt.to_vec());
        }
        PROTO_UDP if !ip.is_fragment => {
            if let Some(udp) = parse_udp(ip.payload) {
                udp_icmp.handle_udp(&ip, &udp);
            }
        }
        PROTO_ICMP if !ip.is_fragment => {
            if let Some(echo) = parse_icmp_echo(ip.payload) {
                udp_icmp.handle_icmp(&ip, &echo, &mut device.tx_queue);
            }
        }
        _ => {}
    }
}

async fn wait_stop(stop_rx: &mut watch::Receiver<bool>) {
    if *stop_rx.borrow() {
        return;
    }
    while stop_rx.changed().await.is_ok() {
        if *stop_rx.borrow() {
            return;
        }
    }
}
