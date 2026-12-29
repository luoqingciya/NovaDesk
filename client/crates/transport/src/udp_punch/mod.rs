mod arq;
mod punch;
mod wire;

#[cfg(test)]
mod tests;

pub use punch::punch_udp_socket;
pub(crate) use wire::is_transient_udp_err;

use crate::TransportError;
use novadesk_domain::SessionRole;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;
use wire::{session_punch_tag, tune_udp_socket, validate_frame_len, RX_APP_CHANNEL_CAP};

struct PumpGuard(JoinHandle<()>);

impl Drop for PumpGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Cancel-safe reservation handle for the UDP ordered data lane.
#[derive(Clone)]
pub struct UdpDataSlot {
    tx_app: mpsc::Sender<Vec<u8>>,
}

pub struct UdpDataPermit {
    permit: mpsc::OwnedPermit<Vec<u8>>,
}

impl UdpDataSlot {
    pub async fn reserve(&self) -> Result<UdpDataPermit, TransportError> {
        let permit = self
            .tx_app
            .clone()
            .reserve_owned()
            .await
            .map_err(|_| TransportError::Closed)?;
        Ok(UdpDataPermit { permit })
    }
}

impl UdpDataPermit {
    pub fn send(self, data: Vec<u8>) -> Result<(), TransportError> {
        validate_frame_len(&data)?;
        self.permit.send(data);
        Ok(())
    }
}

/// Reliable ordered frame transport over a hole-punched `UdpSocket`, with a
/// negotiated non-HOL express lane for latency-sensitive small frames (Input/Control).
pub struct UdpFrameChannel {
    tx_app: mpsc::Sender<Vec<u8>>,
    tx_prio: mpsc::Sender<Vec<u8>>,
    rx_app: mpsc::Receiver<Vec<u8>>,
    prefetched: Option<Vec<u8>>,
    close_done: Arc<Notify>,
    pump_task: Arc<PumpGuard>,
}

pub struct UdpFrameWriter {
    tx_app: mpsc::Sender<Vec<u8>>,
    tx_prio: mpsc::Sender<Vec<u8>>,
    close_done: Arc<Notify>,
    pump_task: Arc<PumpGuard>,
}

pub struct UdpFrameReader {
    rx_app: mpsc::Receiver<Vec<u8>>,
    prefetched: Option<Vec<u8>>,
    _pump_task: Arc<PumpGuard>,
}

async fn close_pump(
    tx_app: mpsc::Sender<Vec<u8>>,
    tx_prio: mpsc::Sender<Vec<u8>>,
    close_done: Arc<Notify>,
    pump_task: Arc<PumpGuard>,
) -> Result<(), TransportError> {
    let notified = close_done.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    drop(tx_app);
    drop(tx_prio);
    // Wait until the pump flushes PKT_CLOSE cleanly, capped at 20ms if congested.
    let _ = tokio::time::timeout(Duration::from_millis(20), notified).await;
    pump_task.0.abort();
    Ok(())
}

impl UdpFrameChannel {
    pub fn new(
        socket: Arc<UdpSocket>,
        peer_addr: SocketAddr,
        session_id: &str,
        role: SessionRole,
    ) -> Self {
        tune_udp_socket(&socket);
        let (tx_in, rx_in) = mpsc::channel::<Vec<u8>>(1);
        let (tx_prio, rx_prio) = mpsc::channel::<Vec<u8>>(32);
        let (tx_out, rx_out) = mpsc::channel::<Vec<u8>>(RX_APP_CHANNEL_CAP);
        let tag = session_punch_tag(session_id);
        let close_done = Arc::new(Notify::new());
        let pump_task = Arc::new(PumpGuard(tokio::spawn(
            arq::run_udp_arq_pump_with_priority(
                socket,
                peer_addr,
                tag,
                role,
                rx_in,
                rx_prio,
                tx_out,
                Duration::from_secs(15),
                Arc::clone(&close_done),
            ),
        )));
        Self {
            tx_app: tx_in,
            tx_prio,
            rx_app: rx_out,
            prefetched: None,
            close_done,
            pump_task,
        }
    }

    /// Waits until the first complete frame is buffered locally without consuming it.
    pub async fn peek_ready(&mut self) -> Result<(), TransportError> {
        if self.prefetched.is_some() {
            return Ok(());
        }
        let frame = self.rx_app.recv().await.ok_or(TransportError::Closed)?;
        self.prefetched = Some(frame);
        Ok(())
    }

    pub async fn send_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        validate_frame_len(&data)?;
        self.tx_app
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn send_priority_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        validate_frame_len(&data)?;
        self.tx_prio
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn recv_binary(&mut self) -> Result<Vec<u8>, TransportError> {
        if let Some(frame) = self.prefetched.take() {
            return Ok(frame);
        }
        self.rx_app.recv().await.ok_or(TransportError::Closed)
    }

    pub async fn close(self) -> Result<(), TransportError> {
        close_pump(self.tx_app, self.tx_prio, self.close_done, self.pump_task).await
    }

    pub fn split(self) -> (UdpFrameWriter, UdpFrameReader) {
        (
            UdpFrameWriter {
                tx_app: self.tx_app,
                tx_prio: self.tx_prio,
                close_done: self.close_done,
                pump_task: Arc::clone(&self.pump_task),
            },
            UdpFrameReader {
                rx_app: self.rx_app,
                prefetched: self.prefetched,
                _pump_task: self.pump_task,
            },
        )
    }
}

impl UdpFrameWriter {
    pub fn data_slot(&self) -> UdpDataSlot {
        UdpDataSlot {
            tx_app: self.tx_app.clone(),
        }
    }

    pub async fn send_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        validate_frame_len(&data)?;
        self.tx_app
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn send_priority_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        validate_frame_len(&data)?;
        self.tx_prio
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn close(self) -> Result<(), TransportError> {
        close_pump(self.tx_app, self.tx_prio, self.close_done, self.pump_task).await
    }
}

impl UdpFrameReader {
    pub async fn recv_binary(&mut self) -> Result<Vec<u8>, TransportError> {
        if let Some(frame) = self.prefetched.take() {
            return Ok(frame);
        }
        self.rx_app.recv().await.ok_or(TransportError::Closed)
    }
}
