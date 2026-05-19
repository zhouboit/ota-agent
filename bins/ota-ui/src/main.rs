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

    // Connect to Core via IPC
    let mut ipc = IpcClient::new(event_tx);
    tokio::spawn(async move {
        ipc.run().await;
    });

    // Main UI loop
    loop {
        tokio::select! {
            Some(event) = event_rx.recv() => {
                tracing::info!(?event, "received IPC event");
                match event {
                    ipc_client::IpcEvent::Connected => {
                        tracing::info!("connected to Core via IPC");
                    }
                    ipc_client::IpcEvent::Disconnected => {
                        tracing::warn!("disconnected from Core");
                        // Watchdog: try to restart Core
                        restart_core().await;
                    }
                    ipc_client::IpcEvent::HeartbeatTimeout => {
                        tracing::error!("Core heartbeat timeout, restarting...");
                        restart_core().await;
                    }
                    ipc_client::IpcEvent::StatusUpdate(data) => {
                        tracing::info!(status = %data, "status update received");
                    }
                    ipc_client::IpcEvent::EnteringMaintenance => {
                        tracing::info!("entering maintenance mode (self-update in progress)");
                        // Stop watchdog timer, show upgrade UI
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

async fn restart_core() {
    #[cfg(target_os = "linux")]
    {
        tracing::info!("attempting to restart ota-core via systemctl");
        match tokio::process::Command::new("systemctl")
            .arg("restart")
            .arg("ota-core")
            .output()
            .await
        {
            Ok(output) => {
                if output.status.success() {
                    tracing::info!("ota-core restarted successfully");
                } else {
                    tracing::error!(
                        status = %output.status,
                        stderr = %String::from_utf8_lossy(&output.stderr),
                        "failed to restart ota-core"
                    );
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to execute systemctl restart");
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        tracing::info!("attempting to restart ota-core via net start");
        match tokio::process::Command::new("net")
            .arg("stop")
            .arg("ota-core")
            .output()
            .await
        {
            Ok(_) => {
                match tokio::process::Command::new("net")
                    .arg("start")
                    .arg("ota-core")
                    .output()
                    .await
                {
                    Ok(output) => {
                        if output.status.success() {
                            tracing::info!("ota-core restarted successfully");
                        } else {
                            tracing::error!("failed to restart ota-core: {}", String::from_utf8_lossy(&output.stderr));
                        }
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "failed to execute net start");
                    }
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to execute net stop");
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        tracing::warn!("restart_core not supported on this platform");
    }
}
