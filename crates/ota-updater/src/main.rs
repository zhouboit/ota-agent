use clap::Parser;
use std::path::PathBuf;
use tracing;

#[derive(Parser, Debug)]
#[command(name = "ota-updater", about = "OTA Agent standalone updater")]
struct Args {
    #[arg(long)]
    core_pid: i32,

    #[arg(long, default_value = "0")]
    ui_pid: i32,

    #[arg(long)]
    staging_dir: PathBuf,

    #[arg(long)]
    install_dir: PathBuf,
}

#[cfg(unix)]
async fn wait_for_pid(pid: i32) {
    use nix::sys::signal;
    use nix::unistd::Pid;

    let pid = Pid::from_raw(pid);
    // Poll until process exits by sending signal 0
    loop {
        match signal::kill(pid, None) {
            Ok(()) => {
                tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;
            }
            Err(_) => {
                tracing::info!(pid = pid.as_raw(), "process exited");
                break;
            }
        }
    }
}

#[cfg(unix)]
async fn terminate_pid(pid: i32) {
    use nix::sys::signal::{self, Signal};
    use nix::unistd::Pid;

    let pid = Pid::from_raw(pid);
    if pid.as_raw() == 0 {
        return;
    }

    // SIGTERM first
    let _ = signal::kill(pid, Signal::SIGTERM);
    tokio::time::sleep(tokio::time::Duration::from_secs(3)).await;

    // Force kill if still alive
    let _ = signal::kill(pid, Signal::SIGKILL);
    tracing::info!(pid = pid.as_raw(), "process terminated");
}

#[tokio::main]
async fn main() {
    let args = Args::parse();

    tracing_subscriber::fmt().init();

    tracing::info!(
        core_pid = args.core_pid,
        ui_pid = args.ui_pid,
        "ota-updater starting"
    );

    // Step 1: Wait for Core to exit
    tracing::info!("waiting for Core process to exit...");
    #[cfg(unix)]
    wait_for_pid(args.core_pid).await;

    #[cfg(not(unix))]
    {
        // Fallback: just wait a moment
        tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;
    }

    // Step 2: Terminate UI
    tracing::info!("terminating UI process...");
    #[cfg(unix)]
    terminate_pid(args.ui_pid).await;

    #[cfg(not(unix))]
    {
        let _ = args.ui_pid;
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
    }

    // Step 3: Atomic file replacement
    let staging = args.staging_dir.join("self-update");
    let install = args.install_dir.clone();

    let replacements = vec![
        ("core.bin", "ota-core"),
        ("ui.bin", "ota-ui"),
    ];

    for (staging_name, _bin_name) in &replacements {
        let src = staging.join(staging_name);
        let dest = install.join(staging_name);
        let old_dest = install.with_file_name(format!("{}.old", staging_name));

        if !src.exists() {
            tracing::warn!(path = %src.display(), "staging file not found, skipping");
            continue;
        }

        // Remove previous .old
        if old_dest.exists() {
            let _ = tokio::fs::remove_file(&old_dest).await;
        }

        // Rename current to .old
        if dest.exists() {
            if let Err(e) = tokio::fs::rename(&dest, &old_dest).await {
                tracing::error!(error = %e, "failed to rename current binary to .old");
                continue;
            }
        }

        // Move new binary into place
        if let Err(e) = tokio::fs::rename(&src, &dest).await {
            tracing::error!(error = %e, "failed to move new binary into place");
            // Attempt rollback
            if old_dest.exists() {
                let _ = tokio::fs::rename(&old_dest, &dest).await;
            }
        }
    }

    tracing::info!("binary replacement complete");

    // Step 4: Start new Core process
    let new_core = install.join("ota-core");
    if new_core.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(&new_core, std::fs::Permissions::from_mode(0o755)).await;
        }

        match tokio::process::Command::new(&new_core).spawn() {
            Ok(child) => {
                tracing::info!(pid = child.id(), "new Core process started");
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to start new Core process");
            }
        }
    } else {
        tracing::error!(path = %new_core.display(), "new Core binary not found");
    }

    tracing::info!("ota-updater exiting");
}
