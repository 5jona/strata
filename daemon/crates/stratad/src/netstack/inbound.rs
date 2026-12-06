//! Host-to-container TCP port forwarder (always-on SSH + dynamic `/proc/<ns_pid>/net/tcp{,6}` scan).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use strata_protocol::constants::DEFAULT_WEB_PORT;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

use crate::netstack::proc_ports::scan_container_listening_ports;
use crate::netstack::tcp_nat::InboundTcpConn;

const SCAN_INTERVAL: Duration = Duration::from_millis(1500);

/// Spawns the inbound host TCP port-forwarding manager for a running isolated container.
pub(super) fn spawn_inbound_forwarder(
    ns_pid: u32,
    ssh_enabled: bool,
    ssh_port: u16,
    inbound_tx: mpsc::Sender<InboundTcpConn>,
    mut stop_rx: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut active: HashMap<u16, watch::Sender<bool>> = HashMap::new();
        let mut failed_ports: HashSet<u16> = HashSet::new();

        if ssh_enabled && ssh_port > 0 {
            ensure_port_bound(ssh_port, &mut active, &mut failed_ports, &inbound_tx).await;
        }

        let mut ticker = tokio::time::interval(SCAN_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = wait_stop(&mut stop_rx) => break,
                _ = ticker.tick() => {
                    let mut desired: BTreeSet<u16> = tokio::task::spawn_blocking(move || {
                        scan_container_listening_ports(ns_pid, &[DEFAULT_WEB_PORT])
                    })
                    .await
                    .unwrap_or_default();

                    if ssh_enabled && ssh_port > 0 {
                        desired.insert(ssh_port);
                    }

                    // Unbind ports no longer listening inside container.
                    let stale: Vec<u16> = active
                        .keys()
                        .copied()
                        .filter(|p| !desired.contains(p))
                        .collect();
                    for port in stale {
                        if let Some(tx) = active.remove(&port) {
                            let _ = tx.send(true);
                        }
                    }
                    failed_ports.retain(|p| desired.contains(p));

                    // Bind newly discovered listening ports.
                    for port in desired {
                        if !active.contains_key(&port) && !failed_ports.contains(&port) {
                            ensure_port_bound(port, &mut active, &mut failed_ports, &inbound_tx)
                                .await;
                        }
                    }
                }
            }
        }

        for (_, tx) in active.drain() {
            let _ = tx.send(true);
        }
    });
}

async fn ensure_port_bound(
    port: u16,
    active: &mut HashMap<u16, watch::Sender<bool>>,
    failed_ports: &mut HashSet<u16>,
    inbound_tx: &mpsc::Sender<InboundTcpConn>,
) {
    let Ok(listener) = TcpListener::bind(("0.0.0.0", port)).await else {
        failed_ports.insert(port);
        return;
    };

    let (port_stop_tx, mut port_stop_rx) = watch::channel(false);
    active.insert(port, port_stop_tx);
    let tx = inbound_tx.clone();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = wait_stop(&mut port_stop_rx) => break,
                res = listener.accept() => {
                    let Ok((stream, _)) = res else {
                        break;
                    };
                    if tx.send(InboundTcpConn { stream, target_port: port }).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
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
