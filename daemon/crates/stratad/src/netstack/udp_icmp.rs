//! Host `uid=0` UDP NAT, `10.200.0.1:53` dynamic Android DNS forwarder, and ICMP dispatch.

use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use strata_protocol::constants::DEFAULT_DNS_SERVERS;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use crate::netstack::icmp::spawn_icmp_echo_proxy;
use crate::netstack::ipv4::{
    GATEWAY_IPV4, ICMP_ECHO_REPLY, ICMP_ECHO_REQUEST, IcmpEcho, ParsedIpv4, UdpPacket,
    build_ipv4_icmp_echo, build_ipv4_udp,
};

const MAX_UDP_FLOWS: usize = 256;
const DNS_REFRESH_TTL: Duration = Duration::from_secs(2);

struct UdpFlow {
    tx: mpsc::Sender<(SocketAddr, Vec<u8>)>,
    last_active: Instant,
}

impl std::fmt::Debug for UdpFlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpFlow")
            .field("closed", &self.tx.is_closed())
            .finish()
    }
}

/// Manages host `uid=0` UDP NAT flows, DNS forwarding, and ICMP Echo proxying.
#[derive(Debug)]
pub(super) struct UdpIcmpRouter {
    sync_android_dns: bool,
    dns_fallback: Vec<Ipv4Addr>,
    android_dns: Arc<RwLock<Vec<Ipv4Addr>>>,
    last_dns_refresh: Instant,
    flows: HashMap<(u16, bool), UdpFlow>,
    tx_pkt_tx: mpsc::Sender<Vec<u8>>,
    icmp_inflight: Arc<AtomicUsize>,
}

impl UdpIcmpRouter {
    #[must_use]
    pub(super) fn new(
        sync_android_dns: bool,
        cfg_dns: &[String],
        tx_pkt_tx: mpsc::Sender<Vec<u8>>,
    ) -> Self {
        let mut fallback: Vec<Ipv4Addr> = cfg_dns
            .iter()
            .filter_map(|s| s.trim().parse::<Ipv4Addr>().ok())
            .collect();
        if fallback.is_empty() {
            fallback = DEFAULT_DNS_SERVERS
                .iter()
                .filter_map(|s| s.parse::<Ipv4Addr>().ok())
                .collect();
        }
        let android_dns = Arc::new(RwLock::new(Vec::new()));
        if sync_android_dns {
            refresh_android_dns_async(Arc::clone(&android_dns));
        }
        Self {
            sync_android_dns,
            dns_fallback: fallback,
            android_dns,
            last_dns_refresh: Instant::now(),
            flows: HashMap::new(),
            tx_pkt_tx,
            icmp_inflight: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Resolves the best current upstream DNS IPv4 server for TCP/UDP port 53 forwarding.
    pub(super) fn current_dns_upstream(&mut self) -> Ipv4Addr {
        if self.sync_android_dns && self.last_dns_refresh.elapsed() >= DNS_REFRESH_TTL {
            self.last_dns_refresh = Instant::now();
            refresh_android_dns_async(Arc::clone(&self.android_dns));
        }
        if let Ok(guard) = self.android_dns.read()
            && let Some(first) = guard.first()
        {
            return *first;
        }
        self.dns_fallback
            .first()
            .copied()
            .unwrap_or(Ipv4Addr::new(223, 5, 5, 5))
    }

    pub(super) fn evict_closed_flows(&mut self) {
        self.flows.retain(|_, flow| !flow.tx.is_closed());
    }

    pub(super) fn handle_udp(&mut self, ip: &ParsedIpv4<'_>, udp: &UdpPacket<'_>) {
        if udp.src_port == 0 || udp.dst_port == 0 {
            return;
        }
        let is_dns = ip.dst == GATEWAY_IPV4 && udp.dst_port == 53;
        let target_ip = if is_dns {
            self.current_dns_upstream()
        } else {
            ip.dst
        };
        let target = SocketAddr::V4(SocketAddrV4::new(target_ip, udp.dst_port));
        let key = (udp.src_port, is_dns);

        let needs_spawn = match self.flows.get_mut(&key) {
            Some(flow) if !flow.tx.is_closed() => {
                flow.last_active = Instant::now();
                let _ = flow.tx.try_send((target, udp.payload.to_vec()));
                false
            }
            _ => true,
        };
        if !needs_spawn {
            return;
        }

        if self.flows.len() >= MAX_UDP_FLOWS {
            self.evict_closed_flows();
            if self.flows.len() >= MAX_UDP_FLOWS
                && let Some(oldest_key) = self
                    .flows
                    .iter()
                    .min_by_key(|(_, f)| f.last_active)
                    .map(|(k, _)| *k)
            {
                self.flows.remove(&oldest_key);
            }
        }

        let (tx, rx) = mpsc::channel::<(SocketAddr, Vec<u8>)>(32);
        let _ = tx.try_send((target, udp.payload.to_vec()));
        self.flows.insert(
            key,
            UdpFlow {
                tx,
                last_active: Instant::now(),
            },
        );
        tokio::spawn(run_udp_flow_task(
            rx,
            self.tx_pkt_tx.clone(),
            ip.src,
            udp.src_port,
            is_dns,
        ));
    }

    pub(super) fn handle_icmp(
        &self,
        ip: &ParsedIpv4<'_>,
        echo: &IcmpEcho<'_>,
        direct_tx: &mut VecDeque<Vec<u8>>,
    ) {
        if echo.icmp_type != ICMP_ECHO_REQUEST {
            return;
        }
        if ip.dst == GATEWAY_IPV4 {
            if let Some(reply) = build_ipv4_icmp_echo(
                GATEWAY_IPV4,
                ip.src,
                ICMP_ECHO_REPLY,
                echo.id,
                echo.seq,
                echo.payload,
            ) {
                direct_tx.push_back(reply);
            }
            return;
        }
        spawn_icmp_echo_proxy(
            &self.icmp_inflight,
            ip.src,
            ip.dst,
            echo.id,
            echo.seq,
            echo.payload.to_vec(),
            self.tx_pkt_tx.clone(),
        );
    }
}

fn refresh_android_dns_async(slot: Arc<RwLock<Vec<Ipv4Addr>>>) {
    tokio::task::spawn_blocking(move || {
        let parsed: Vec<Ipv4Addr> = strata_sys::net::read_android_dns_servers()
            .into_iter()
            .filter_map(|s| s.parse::<Ipv4Addr>().ok())
            .collect();
        if let Ok(mut guard) = slot.write() {
            *guard = parsed;
        }
    });
}

async fn run_udp_flow_task(
    mut rx: mpsc::Receiver<(SocketAddr, Vec<u8>)>,
    tx_pkt_tx: mpsc::Sender<Vec<u8>>,
    container_ip: Ipv4Addr,
    sport: u16,
    is_dns: bool,
) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return;
    };
    let idle_ttl = Duration::from_secs(if is_dns { 15 } else { 60 });
    let mut recv_buf = vec![0_u8; 4096];

    loop {
        let idle = tokio::time::sleep(idle_ttl);
        tokio::select! {
            _ = idle => break,
            maybe_out = rx.recv() => {
                let Some((target, data)) = maybe_out else {
                    break;
                };
                let _ = sock.send_to(&data, target).await;
            }
            res = sock.recv_from(&mut recv_buf) => {
                let Ok((n, remote)) = res else {
                    break;
                };
                let (src_ip, src_port) = if is_dns {
                    (GATEWAY_IPV4, 53)
                } else if let SocketAddr::V4(v4) = remote {
                    (*v4.ip(), v4.port())
                } else {
                    continue;
                };
                if let Some(pkt) = build_ipv4_udp(src_ip, src_port, container_ip, sport, &recv_buf[..n])
                    && tx_pkt_tx.send(pkt).await.is_err()
                {
                    break;
                }
            }
        }
    }
}
