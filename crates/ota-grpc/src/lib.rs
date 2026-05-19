pub mod proto {
    tonic::include_proto!("ota.v1");
}

use futures_util::StreamExt;
use proto::{
    device_stream_service_client::DeviceStreamServiceClient, DeviceUpstream, UpgradeCommand,
};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;

use ota_monitor::SystemMetrics;

#[derive(Debug, Error)]
pub enum GrpcError {
    #[error("connection failed: {0}")]
    ConnectionFailed(#[from] tonic::transport::Error),
    #[error("gRPC status error: {0}")]
    Status(#[from] tonic::Status),
    #[error("send error: {0}")]
    SendError(String),
}

pub struct GrpcClient {
    endpoint: String,
    device_id: String,
    os_type: String,
    current_version: String,
    max_reconnect_delay: Duration,
}

impl GrpcClient {
    pub fn new(
        endpoint: String,
        device_id: String,
        os_type: String,
        current_version: String,
    ) -> Self {
        Self {
            endpoint,
            device_id,
            os_type,
            current_version,
            max_reconnect_delay: Duration::from_secs(60),
        }
    }

    pub async fn run(
        &self,
        cmd_tx: mpsc::Sender<UpgradeCommand>,
        metrics_rx: watch::Receiver<SystemMetrics>,
        mut progress_rx: mpsc::Receiver<proto::UpgradeProgress>,
    ) {
        let mut reconnect_delay = Duration::from_secs(1);

        loop {
            match self.try_connect(&cmd_tx, &metrics_rx, &mut progress_rx).await {
                Ok(()) => {
                    reconnect_delay = Duration::from_secs(1);
                    tracing::info!("gRPC stream closed gracefully, reconnecting...");
                }
                Err(e) => {
                    tracing::error!(error = %e, delay_ms = reconnect_delay.as_millis(), "gRPC connection error, reconnecting...");
                    tokio::time::sleep(reconnect_delay).await;
                    reconnect_delay = (reconnect_delay * 2).min(self.max_reconnect_delay);
                }
            }
        }
    }

    async fn try_connect(
        &self,
        cmd_tx: &mpsc::Sender<UpgradeCommand>,
        metrics_rx: &watch::Receiver<SystemMetrics>,
        progress_rx: &mut mpsc::Receiver<proto::UpgradeProgress>,
    ) -> Result<(), GrpcError> {
        let addr = format!("http://{}", self.endpoint);
        tracing::info!(%addr, "connecting to cloud gRPC server");

        let channel = tonic::transport::Endpoint::from_shared(addr.clone())?
            .connect()
            .await?;
        let mut client = DeviceStreamServiceClient::new(channel);

        let (upstream_tx, upstream_rx) = mpsc::channel::<DeviceUpstream>(64);

        // Send initial DeviceInfo
        let info = DeviceUpstream {
            payload: Some(proto::device_upstream::Payload::Info(
                proto::DeviceInfo {
                    device_id: self.device_id.clone(),
                    os_type: self.os_type.clone(),
                    current_version: self.current_version.clone(),
                },
            )),
        };
        if upstream_tx.send(info).await.is_err() {
            return Err(GrpcError::SendError("failed to send device info".into()));
        }

        let response = client.connect_device(ReceiverStream::new(upstream_rx)).await?;
        let mut downstream = response.into_inner();

        let mut metrics_tick = tokio::time::interval(Duration::from_secs(5));

        loop {
            tokio::select! {
                // Receive commands from cloud
                msg = downstream.next() => {
                    match msg {
                        Some(Ok(downstream_msg)) => {
                            if let Some(proto::device_downstream::Payload::UpgradeCmd(cmd)) = downstream_msg.payload {
                                tracing::info!(task_id = %cmd.task_id, "received upgrade command");
                                if cmd_tx.send(cmd).await.is_err() {
                                    tracing::error!("failed to forward upgrade command, receiver dropped");
                                    break;
                                }
                            }
                        }
                        Some(Err(e)) => {
                            return Err(GrpcError::Status(e));
                        }
                        None => {
                            tracing::info!("cloud stream closed");
                            return Ok(());
                        }
                    }
                }

                // Send periodic metrics
                _ = metrics_tick.tick() => {
                    let metrics = metrics_rx.borrow().clone();
                    let msg = DeviceUpstream {
                        payload: Some(proto::device_upstream::Payload::Metrics(
                            proto::SystemMetrics {
                                cpu_usage_percent: metrics.cpu_usage,
                                memory_usage_percent: metrics.memory_usage,
                                disk_usage_percent: metrics.disk_usage,
                            },
                        )),
                    };
                    if upstream_tx.send(msg).await.is_err() {
                        tracing::error!("failed to send metrics upstream");
                        break;
                    }
                }

                // Forward progress updates
                progress = progress_rx.recv() => {
                    match progress {
                        Some(progress) => {
                            let msg = DeviceUpstream {
                                payload: Some(proto::device_upstream::Payload::Progress(progress)),
                            };
                            if upstream_tx.send(msg).await.is_err() {
                                tracing::error!("failed to send progress upstream");
                                break;
                            }
                        }
                        None => break,
                    }
                }
            }
        }

        Ok(())
    }
}
