mod autostart;

use clap::Parser;
use ota_service_lib::{
    default_install_dir, default_staging_dir, process_manager::ControlCommand, update_watcher::UpdateWatcher,
};
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "ota-service", about = "OTA Agent service launcher — manages Core and UI processes")]
struct Args {
    /// Register ota-service for auto-start on boot (requires admin on Windows)
    #[arg(long)]
    install: bool,

    /// Unregister ota-service from auto-start
    #[arg(long)]
    uninstall: bool,

    /// Check if ota-service is registered for auto-start
    #[arg(long)]
    status: bool,

    #[arg(long, default_value_t = default_install_dir().to_string_lossy().into())]
    install_dir: String,

    #[arg(long, default_value_t = default_staging_dir().to_string_lossy().into())]
    staging_dir: String,
}

fn resolve_exe_path() -> std::path::PathBuf {
    #[cfg(target_os = "windows")]
    {
        // Use the actual running exe path
        std::env::current_exe().unwrap_or_else(|_| {
            std::path::PathBuf::from(r"C:\Program Files\ota-agent\ota-service.exe")
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::current_exe().unwrap_or_else(|_| {
            std::path::PathBuf::from("/opt/ota-agent/ota-service")
        })
    }
}

#[tokio::main]
async fn main() {
    let args = Args::parse();

    // Handle --install / --uninstall / --status (synchronous, exit after)
    if args.install {
        let exe_path = resolve_exe_path();
        match autostart::register_autostart(&exe_path) {
            Ok(()) => println!("Auto-start registered: {}", exe_path.display()),
            Err(e) => {
                eprintln!("Failed to register auto-start: {e}");
                #[cfg(target_os = "windows")]
                eprintln!("Note: administrator privileges are required on Windows.");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.uninstall {
        match autostart::unregister_autostart() {
            Ok(()) => println!("Auto-start unregistered."),
            Err(e) => {
                eprintln!("Failed to unregister auto-start: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.status {
        match autostart::is_registered() {
            Ok(true) => println!("ota-service is registered for auto-start."),
            Ok(false) => println!("ota-service is NOT registered for auto-start."),
            Err(e) => {
                eprintln!("Failed to check auto-start status: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    // Default: run the 3-thread service manager
    run_service(args).await;
}

async fn run_service(args: Args) {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("ota_service=info".parse().unwrap()))
        .init();

    let install_dir = std::path::PathBuf::from(&args.install_dir);
    let staging_dir = std::path::PathBuf::from(&args.staging_dir);

    tracing::info!(
        install_dir = %install_dir.display(),
        staging_dir = %staging_dir.display(),
        "ota-service starting"
    );

    // Control channels: service → process managers
    let (core_ctrl_tx, core_ctrl_rx) = mpsc::channel::<ControlCommand>(16);
    let (ui_ctrl_tx, ui_ctrl_rx) = mpsc::channel::<ControlCommand>(16);

    // ─── Thread 1: Core process manager ───
    let core_binary = install_dir.join("ota-core");
    let mut core_manager = ota_service_lib::process_manager::ProcessManager::new(
        "ota-core",
        core_binary,
        vec![],
    );
    let core_handle = tokio::spawn(async move {
        core_manager.run(core_ctrl_rx).await;
    });

    // Wait for Core to be running before starting UI
    tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;

    // ─── Thread 2: UI process manager ───
    let ui_binary = install_dir.join("ota-ui");
    let mut ui_manager = ota_service_lib::process_manager::ProcessManager::new(
        "ota-ui",
        ui_binary,
        vec![],
    );
    let ui_handle = tokio::spawn(async move {
        ui_manager.run(ui_ctrl_rx).await;
    });

    // ─── Thread 3: Update watcher ───
    let watcher = UpdateWatcher::new(staging_dir, install_dir, core_ctrl_tx, ui_ctrl_tx);
    let watcher_handle = tokio::spawn(async move {
        watcher.run().await;
    });

    // ─── Signal handler: graceful shutdown ───
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
        let mut sigint = signal(SignalKind::interrupt()).expect("failed to install SIGINT handler");

        tokio::select! {
            _ = sigterm.recv() => {
                tracing::info!("received SIGTERM, shutting down");
            }
            _ = sigint.recv() => {
                tracing::info!("received SIGINT, shutting down");
            }
        }
    }

    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await.ok();
        tracing::info!("received Ctrl+C, shutting down");
    }

    tracing::info!("waiting for threads to finish...");
    let _ = core_handle.await;
    let _ = ui_handle.await;
    watcher_handle.abort();

    tracing::info!("ota-service shutdown complete");
}
