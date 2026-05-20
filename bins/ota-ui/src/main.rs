mod ipc_client;

use clap::Parser;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

use ipc_client::IpcClient;

#[derive(Parser, Debug)]
#[command(name = "ota-ui", about = "OTA Agent UI")]
struct Args {
    #[arg(long, default_value = "false")]
    headless: bool,
}

#[tokio::main]
async fn main() {
    let _args = Args::parse();

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("ota_ui=debug".parse().unwrap()))
        .init();

    tracing::info!("starting ota-ui");

    let (event_tx, mut event_rx) = mpsc::channel::<ipc_client::IpcEvent>(64);

    // Connect to Core via IPC (display-only, no watchdog responsibility)
    let mut ipc = IpcClient::new(event_tx);
    tokio::spawn(async move {
        ipc.run().await;
    });

    // Main UI loop — display events, no process management
    loop {
        tokio::select! {
            Some(event) = event_rx.recv() => {
                tracing::info!(?event, "received IPC event");
                match event {
                    ipc_client::IpcEvent::Connected => {
                        tracing::info!("connected to Core via IPC");
                    }
                    ipc_client::IpcEvent::Disconnected => {
                        tracing::warn!("disconnected from Core, will reconnect automatically");
                    }
                    ipc_client::IpcEvent::HeartbeatTimeout => {
                        tracing::warn!("Core heartbeat timeout, will reconnect");
                    }
                    ipc_client::IpcEvent::StatusUpdate(data) => {
                        tracing::info!(status = %data, "status update received");
                    }
                    ipc_client::IpcEvent::EnteringMaintenance => {
                        tracing::info!("entering maintenance mode (self-update in progress)");
                    }
                }
            }

            _ = tokio::signal::ctrl_c() => {
                tracing::info!("received Ctrl+C, shutting down");
                break;
            }
        }
    }

    tracing::info!("ota-ui shutdown complete");
}
