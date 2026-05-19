mod watchdog;

use clap::Parser;
use ota_engine::OtaEngine;
use ota_grpc::proto::UpgradeCommand;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

use ota_http;
use ota_ipc;
use ota_monitor;
use ota_state::{self, OtaState};

#[derive(Parser, Debug)]
#[command(name = "ota-core", about = "OTA Agent Core daemon")]
struct Args {
    #[arg(long, default_value = "unknown-device")]
    device_id: String,

    #[arg(long, default_value = "localhost:50051")]
    cloud_endpoint: String,

    #[arg(long)]
    state_path: Option<String>,
}

fn os_type() -> String {
    #[cfg(target_os = "linux")]
    {
        "Ubuntu".to_string()
    }
    #[cfg(target_os = "windows")]
    {
        "Windows".to_string()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        "Unknown".to_string()
    }
}

#[tokio::main]
async fn main() {
    let args = Args::parse();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::from_default_env().add_directive("ota_core=debug".parse().unwrap()),
        )
        .init();

    tracing::info!(device_id = %args.device_id, "starting ota-core");

    let state_path = args
        .state_path
        .map(|p| p.into())
        .unwrap_or_else(ota_state::default_state_path);

    // Boot recovery check
    let engine = OtaEngine::with_defaults();
    boot_recovery(&state_path, &engine).await;

    // Start monitoring
    let (_metrics_tx, metrics_rx) = ota_monitor::spawn_monitor();

    // Start HTTP server
    ota_http::spawn_http_server(metrics_rx.clone());

    // Start IPC server (for UI to connect)
    let (ipc_frame_tx, mut ipc_frame_rx) = mpsc::channel(64);
    tokio::spawn(async move {
        if let Err(e) = ota_ipc::spawn_ipc_server(ipc_frame_tx).await {
            tracing::error!(error = %e, "IPC server failed");
        }
    });

    // Start UI watchdog (Core watches UI)
    let mut ui_watchdog = watchdog::UiWatchdog::new();

    // gRPC channel for receiving upgrade commands
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<UpgradeCommand>(16);
    let (progress_tx, progress_rx) = mpsc::channel(16);

    // Start gRPC client
    let grpc_client = ota_grpc::GrpcClient::new(
        args.cloud_endpoint,
        args.device_id,
        os_type(),
        env!("CARGO_PKG_VERSION").to_string(),
    );
    tokio::spawn(async move {
        grpc_client.run(cmd_tx, metrics_rx, progress_rx).await;
    });

    // Start watching UI
    tokio::spawn(async move {
        ui_watchdog.run().await;
    });

    // Main loop: process upgrade commands and IPC events
    loop {
        tokio::select! {
            Some(cmd) = cmd_rx.recv() => {
                tracing::info!(
                    task_id = %cmd.task_id,
                    target = %cmd.target_version,
                    is_self = cmd.is_self_upgrade,
                    "received upgrade command"
                );

                if cmd.is_self_upgrade {
                    match engine.run_self_update(&cmd.task_id, &cmd.download_url, &cmd.sha256).await {
                        Ok(()) => {
                            // Core will exit after spawning updater
                            tracing::info!("self-update initiated, Core will exit");
                            break;
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "self-update failed");
                            let progress = ota_grpc::proto::UpgradeProgress {
                                task_id: cmd.task_id.clone(),
                                state: ota_grpc::proto::upgrade_progress::State::InstallFailed as i32,
                                progress_percent: 0,
                                error_message: e.to_string(),
                            };
                            let _ = progress_tx.send(progress).await;
                        }
                    }
                } else {
                    let task_id = cmd.task_id.clone();
                    match engine.run_app_update(
                        &cmd.task_id,
                        &cmd.download_url,
                        &cmd.sha256,
                        &cmd.install_args,
                        |p| {
                            tracing::debug!(task_id = %task_id, progress = p, "download progress");
                        },
                    ).await {
                        Ok(()) => {
                            let progress = ota_grpc::proto::UpgradeProgress {
                                task_id: task_id.clone(),
                                state: ota_grpc::proto::upgrade_progress::State::Success as i32,
                                progress_percent: 100,
                                error_message: String::new(),
                            };
                            let _ = progress_tx.send(progress).await;
                        }
                        Err(e) => {
                            tracing::error!(error = %e, "app update failed");
                            let progress = ota_grpc::proto::UpgradeProgress {
                                task_id: task_id.clone(),
                                state: ota_grpc::proto::upgrade_progress::State::InstallFailed as i32,
                                progress_percent: 0,
                                error_message: e.to_string(),
                            };
                            let _ = progress_tx.send(progress).await;
                        }
                    }
                }
            }

            Some(frame) = ipc_frame_rx.recv() => {
                tracing::trace!(?frame, "received IPC frame from UI");
            }

            _ = tokio::signal::ctrl_c() => {
                tracing::info!("received Ctrl+C, shutting down");
                break;
            }
        }
    }

    tracing::info!("ota-core shutdown complete");
}

async fn boot_recovery(state_path: &std::path::Path, _engine: &OtaEngine) {
    match ota_state::load_state(state_path) {
        Ok(OtaState::Idle) => {
            tracing::info!("boot: state is Idle, normal startup");
        }
        Ok(OtaState::SelfUpgradingExecuting { ref task_id }) => {
            tracing::warn!(task_id, "boot: previous self-update was interrupted, performing rollback");
            // TODO: check if new binary is valid; if not, rollback
            ota_state::reset_state(state_path).ok();
        }
        Ok(OtaState::Downloading { ref task_id, .. }) | Ok(OtaState::Installing { ref task_id, .. }) => {
            tracing::warn!(task_id, "boot: previous update was interrupted, resetting state");
            ota_state::reset_state(state_path).ok();
        }
        Ok(OtaState::SelfUpgradingStaging { ref task_id }) => {
            tracing::warn!(task_id, "boot: self-update staging was interrupted, resetting state");
            ota_state::reset_state(state_path).ok();
        }
        Ok(OtaState::Verifying { ref task_id }) => {
            tracing::warn!(task_id, "boot: verification was interrupted, resetting state");
            ota_state::reset_state(state_path).ok();
        }
        Ok(OtaState::Rollback { ref task_id, .. }) => {
            tracing::warn!(task_id, "boot: previous rollback state, resetting");
            ota_state::reset_state(state_path).ok();
        }
        Err(e) => {
            tracing::error!(error = %e, "boot: failed to load state, starting fresh");
            ota_state::reset_state(state_path).ok();
        }
    }
}
