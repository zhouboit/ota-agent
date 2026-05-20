use crate::process_manager::ControlCommand;
use std::path::PathBuf;
use std::time::Duration;
use tokio::fs;
use tokio::sync::mpsc;
use tokio::time;
use tracing;

const WATCH_INTERVAL: Duration = Duration::from_secs(5);

pub struct UpdateWatcher {
    staging_dir: PathBuf,
    install_dir: PathBuf,
    core_restart_tx: mpsc::Sender<ControlCommand>,
    ui_restart_tx: mpsc::Sender<ControlCommand>,
}

impl UpdateWatcher {
    pub fn new(
        staging_dir: PathBuf,
        install_dir: PathBuf,
        core_restart_tx: mpsc::Sender<ControlCommand>,
        ui_restart_tx: mpsc::Sender<ControlCommand>,
    ) -> Self {
        Self {
            staging_dir,
            install_dir,
            core_restart_tx,
            ui_restart_tx,
        }
    }

    pub async fn run(&self) {
        tracing::info!(
            staging = %self.staging_dir.display(),
            install = %self.install_dir.display(),
            "update watcher started"
        );

        let mut ticker = time::interval(WATCH_INTERVAL);

        loop {
            ticker.tick().await;

            if let Err(e) = self.check_staging().await {
                tracing::error!(error = %e, "update check failed");
            }
        }
    }

    async fn check_staging(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // Check for core update: staging/core/ota-core.flag
        let core_flag = self.staging_dir.join("core").join("ota-core.flag");
        if core_flag.exists() {
            tracing::info!("core update flag detected, performing update");
            self.perform_update("core", "ota-core", &self.core_restart_tx).await?;
        }

        // Check for UI update: staging/ui/ota-ui.flag
        let ui_flag = self.staging_dir.join("ui").join("ota-ui.flag");
        if ui_flag.exists() {
            tracing::info!("ui update flag detected, performing update");
            self.perform_update("ui", "ota-ui", &self.ui_restart_tx).await?;
        }

        Ok(())
    }

    async fn perform_update(
        &self,
        target: &str,
        binary_name: &str,
        restart_tx: &mpsc::Sender<ControlCommand>,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let staging_subdir = self.staging_dir.join(target);
        let new_binary = staging_subdir.join(binary_name);
        let installed_binary = self.install_dir.join(binary_name);
        let old_backup = self.install_dir.with_file_name(format!("{}.old", binary_name));

        // Verify new binary exists
        if !new_binary.exists() {
            tracing::error!(path = %new_binary.display(), "new binary not found in staging, removing stale flag");
            let _ = fs::remove_file(staging_subdir.join(format!("{}.flag", binary_name))).await;
            return Err("new binary not found".into());
        }

        // Remove previous .old backup
        if old_backup.exists() {
            fs::remove_file(&old_backup).await?;
        }

        // Stop the target process via control channel
        tracing::info!(target, "stopping process for update");
        if restart_tx.send(ControlCommand::Restart).await.is_err() {
            return Err("failed to send restart command".into());
        }

        // Wait briefly for process to fully stop
        time::sleep(Duration::from_secs(2)).await;

        // Atomic replacement: rename current → .old, then staging → current
        if installed_binary.exists() {
            fs::rename(&installed_binary, &old_backup).await?;
            tracing::info!(old = %old_backup.display(), "current binary backed up");
        }

        fs::rename(&new_binary, &installed_binary).await?;
        tracing::info!(target, path = %installed_binary.display(), "new binary installed");

        // Set executable permission on Unix
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&installed_binary, std::fs::Permissions::from_mode(0o755)).await?;
        }

        // Remove the flag file to indicate install complete
        let flag_path = staging_subdir.join(format!("{}.flag", binary_name));
        fs::remove_file(&flag_path).await?;

        // Clean up staging subdirectory
        let _ = fs::remove_dir_all(&staging_subdir).await;

        tracing::info!(target, "update complete");
        Ok(())
    }
}
