//! Async host `TcpStream` reader/writer pump tasks and `smoltcp` socket buffer bridging.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp::{self, SocketBuffer, State as TcpState};
use smoltcp::wire::Ipv4Address;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, watch};

pub(super) const TCP_CHUNK_BYTES: usize = 16 * 1024;
const TCP_BUF_BYTES: usize = 64 * 1024;

pub(super) struct TcpBridge {
    pub(super) handle: SocketHandle,
    pub(super) tuple_key: (Ipv4Address, u16, Ipv4Address, u16),
    pub(super) from_host_rx: mpsc::Receiver<Vec<u8>>,
    pub(super) from_host_eof: bool,
    pub(super) pending_tx: Vec<u8>,
    pub(super) pending_offset: usize,
    pub(super) to_host_tx: Option<mpsc::Sender<Vec<u8>>>,
    pub(super) host_abort_tx: watch::Sender<bool>,
    pub(super) aborted_by_host: Arc<AtomicBool>,
    pub(super) was_established: bool,
    pub(super) close_sent: bool,
}

impl TcpBridge {
    pub(super) fn new(
        handle: SocketHandle,
        tuple_key: (Ipv4Address, u16, Ipv4Address, u16),
        from_host_rx: mpsc::Receiver<Vec<u8>>,
        to_host_tx: mpsc::Sender<Vec<u8>>,
        host_abort_tx: watch::Sender<bool>,
        aborted_by_host: Arc<AtomicBool>,
    ) -> Self {
        Self {
            handle,
            tuple_key,
            from_host_rx,
            from_host_eof: false,
            pending_tx: Vec::new(),
            pending_offset: 0,
            to_host_tx: Some(to_host_tx),
            host_abort_tx,
            aborted_by_host,
            was_established: false,
            close_sent: false,
        }
    }
}

pub(super) fn new_tcp_socket() -> tcp::Socket<'static> {
    let mut sock = tcp::Socket::new(
        SocketBuffer::new(vec![0_u8; TCP_BUF_BYTES]),
        SocketBuffer::new(vec![0_u8; TCP_BUF_BYTES]),
    );
    sock.set_nagle_enabled(false);
    sock.set_ack_delay(None);
    sock.set_keep_alive(Some(smoltcp::time::Duration::from_secs(30)));
    sock
}

/// Transfers buffered bytes between a `TcpBridge` and its `smoltcp` socket; returns `true` when closed.
pub(super) fn pump_bridge_socket(
    bridge: &mut TcpBridge,
    sock: &mut tcp::Socket<'_>,
    buf: &mut [u8],
) -> bool {
    if bridge.aborted_by_host.load(Ordering::Acquire) {
        sock.abort();
    }
    if sock.may_recv() {
        bridge.was_established = true;
    }
    while sock.can_recv() {
        let action = {
            let Some(tx) = bridge.to_host_tx.as_ref() else {
                break;
            };
            match tx.try_reserve() {
                Ok(permit) => match sock.recv_slice(buf) {
                    Ok(n) if n > 0 => {
                        permit.send(buf[..n].to_vec());
                        0
                    }
                    _ => 1,
                },
                Err(TrySendError::Full(())) => 1,
                Err(TrySendError::Closed(())) => 2,
            }
        };
        if action == 1 {
            break;
        }
        if action == 2 {
            bridge.to_host_tx = None;
            sock.abort();
            break;
        }
    }
    if (bridge.was_established && !sock.may_recv() || sock.state() == TcpState::Closed)
        && bridge.to_host_tx.is_some()
    {
        bridge.to_host_tx = None;
    }

    if sock.can_send() {
        if bridge.pending_offset < bridge.pending_tx.len() {
            if let Ok(n) = sock.send_slice(&bridge.pending_tx[bridge.pending_offset..]) {
                bridge.pending_offset += n;
            }
            if bridge.pending_offset >= bridge.pending_tx.len() {
                bridge.pending_tx.clear();
                bridge.pending_offset = 0;
            }
        }
        while sock.can_send()
            && bridge.pending_offset >= bridge.pending_tx.len()
            && !bridge.from_host_eof
        {
            match bridge.from_host_rx.try_recv() {
                Ok(chunk) if !chunk.is_empty() => match sock.send_slice(&chunk) {
                    Ok(n) if n < chunk.len() => {
                        bridge.pending_tx = chunk;
                        bridge.pending_offset = n;
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => {
                        bridge.pending_tx = chunk;
                        bridge.pending_offset = 0;
                        break;
                    }
                },
                Ok(_) => {}
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => bridge.from_host_eof = true,
            }
        }
    }

    if bridge.from_host_eof
        && bridge.pending_offset >= bridge.pending_tx.len()
        && !bridge.close_sent
        && sock.state() != TcpState::Closed
    {
        sock.close();
        bridge.close_sent = true;
    }
    sock.state() == TcpState::Closed && !sock.can_recv()
}

/// Connects to `target` from host `uid=0` and pumps bytes with the `smoltcp` bridge.
pub(super) async fn run_outbound_host_task(
    target: SocketAddr,
    from_host_tx: mpsc::Sender<Vec<u8>>,
    to_host_rx: mpsc::Receiver<Vec<u8>>,
    mut abort_rx: watch::Receiver<bool>,
    aborted_by_host: Arc<AtomicBool>,
    wake_tx: mpsc::Sender<()>,
) {
    let stream = tokio::select! {
        _ = wait_abort(&mut abort_rx) => return,
        res = TcpStream::connect(target) => match res {
            Ok(s) => s,
            Err(_) => {
                aborted_by_host.store(true, Ordering::Release);
                let _ = wake_tx.try_send(());
                return;
            }
        }
    };
    pump_host_stream(
        stream,
        from_host_tx,
        to_host_rx,
        abort_rx,
        aborted_by_host,
        wake_tx,
    )
    .await;
}

/// Bidirectionally pumps an accepted or connected host `TcpStream` until EOF or abort.
pub(super) async fn pump_host_stream(
    stream: TcpStream,
    from_host_tx: mpsc::Sender<Vec<u8>>,
    mut to_host_rx: mpsc::Receiver<Vec<u8>>,
    mut abort_rx: watch::Receiver<bool>,
    aborted_by_host: Arc<AtomicBool>,
    wake_tx: mpsc::Sender<()>,
) {
    let _ = stream.set_nodelay(true);
    let (mut reader, mut writer) = stream.into_split();

    let mut abort_w = abort_rx.clone();
    let writer_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = wait_abort(&mut abort_w) => break,
                maybe_chunk = to_host_rx.recv() => {
                    let Some(chunk) = maybe_chunk else {
                        let _ = writer.shutdown().await;
                        break;
                    };
                    if writer.write_all(&chunk).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut buf = vec![0_u8; TCP_CHUNK_BYTES];
    loop {
        tokio::select! {
            _ = wait_abort(&mut abort_rx) => break,
            res = reader.read(&mut buf) => match res {
                Ok(0) => break,
                Ok(n) => {
                    if from_host_tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                    let _ = wake_tx.try_send(());
                }
                Err(_) => {
                    aborted_by_host.store(true, Ordering::Release);
                    break;
                }
            }
        }
    }
    drop(from_host_tx);
    let _ = wake_tx.try_send(());
    writer_task.abort();
}

async fn wait_abort(abort_rx: &mut watch::Receiver<bool>) {
    if *abort_rx.borrow() {
        return;
    }
    while abort_rx.changed().await.is_ok() {
        if *abort_rx.borrow() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smoltcp::iface::SocketSet;

    #[test]
    fn keeps_to_host_tx_open_before_handshake_completes() {
        let mut sockets = SocketSet::new(Vec::new());
        let mut sock = new_tcp_socket();
        sock.listen(2222).expect("listen");
        let handle = sockets.add(sock);
        let (_from_tx, from_rx) = mpsc::channel(4);
        let (to_tx, _to_rx) = mpsc::channel(4);
        let (abort_tx, _abort_rx) = watch::channel(false);
        let mut bridge = TcpBridge::new(
            handle,
            (
                Ipv4Address::new(10, 200, 0, 2),
                12345,
                Ipv4Address::new(10, 200, 0, 1),
                2222,
            ),
            from_rx,
            to_tx,
            abort_tx,
            Arc::new(AtomicBool::new(false)),
        );
        let mut buf = [0_u8; 1024];
        let closed = pump_bridge_socket(
            &mut bridge,
            sockets.get_mut::<tcp::Socket<'_>>(handle),
            &mut buf,
        );
        assert!(!closed);
        assert!(bridge.to_host_tx.is_some());
    }
}
