use ota_ipc::frame::{decode_frame, encode_frame, IpcFrame};
use ota_ipc::frame::BusinessPayload;
use serde_json::Value;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::{self, Sleep};
use tracing;

#[derive(Debug, Clone)]
pub enum IpcEvent {
    Connected,
    Disconnected,
    HeartbeatTimeout,
    StatusUpdate(Value),
    EnteringMaintenance,
}

pub struct IpcClient {
    event_tx: mpsc::Sender<IpcEvent>,
}

impl IpcClient {
    pub fn new(event_tx: mpsc::Sender<IpcEvent>) -> Self {
        Self { event_tx }
    }

    pub async fn run(&mut self) {
        let mut reconnect_delay = Duration::from_secs(1);

        loop {
            match self.connect_and_listen().await {
                Ok(()) => {
                    reconnect_delay = Duration::from_secs(1);
                    tracing::info!("IPC connection closed gracefully");
                }
                Err(_) => {
                    let _ = self.event_tx.send(IpcEvent::Disconnected).await;
                    tracing::warn!(
                        delay_ms = reconnect_delay.as_millis(),
                        "IPC connection lost, reconnecting..."
                    );
                    time::sleep(reconnect_delay).await;
                    reconnect_delay = (reconnect_delay * 2).min(Duration::from_secs(60));
                }
            }
        }
    }

    async fn connect_and_listen(&mut self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let addr = ota_ipc::ipc_socket_path();
        let stream = UnixStream::connect(&addr).await?;
        tracing::info!(addr = %addr, "connected to Core IPC");
        let _ = self.event_tx.send(IpcEvent::Connected).await;

        let (reader, mut writer) = stream.into_split();
        let mut reader = reader;

        let mut heartbeat_interval = time::interval(Duration::from_secs(2));
        let heartbeat_timeout = self.reset_sleep(Duration::from_secs(6));
        tokio::pin!(heartbeat_timeout);

        loop {
            tokio::select! {
                // Send heartbeat ping
                _ = heartbeat_interval.tick() => {
                    let ping_bytes = encode_frame(&IpcFrame::Ping)?;
                    if let Err(e) = writer.write_all(&ping_bytes).await {
                        tracing::error!(error = %e, "failed to send ping");
                        return Err(e.into());
                    }
                }

                // Heartbeat timeout
                _ = &mut heartbeat_timeout => {
                    tracing::error!("heartbeat timeout: no Pong received within 6s");
                    let _ = self.event_tx.send(IpcEvent::HeartbeatTimeout).await;
                    return Err("heartbeat timeout".into());
                }

                // Receive frames
                result = decode_frame(&mut reader) => {
                    match result {
                        Ok(frame) => {
                            // Reset heartbeat timeout on any received frame
                            heartbeat_timeout.set(self.reset_sleep(Duration::from_secs(6)));

                            match frame {
                                IpcFrame::Pong => {
                                    tracing::trace!("received Pong from Core");
                                }
                                IpcFrame::Ping => {
                                    let pong_bytes = encode_frame(&IpcFrame::Pong)?;
                                    writer.write_all(&pong_bytes).await?;
                                }
                                IpcFrame::BusinessData(payload) => {
                                    self.handle_business_data(payload).await;
                                }
                            }
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "IPC read error");
                            return Err(e.into());
                        }
                    }
                }
            }
        }
    }

    fn reset_sleep(&self, duration: Duration) -> Sleep {
        time::sleep(duration)
    }

    async fn handle_business_data(&self, payload: BusinessPayload) {
        match payload.msg_type.as_str() {
            "StatusUpdate" => {
                let _ = self.event_tx.send(IpcEvent::StatusUpdate(payload.data)).await;
            }
            "EnteringMaintenance" => {
                let _ = self.event_tx.send(IpcEvent::EnteringMaintenance).await;
            }
            other => {
                tracing::debug!(msg_type = other, "unknown business message type");
            }
        }
    }
}
