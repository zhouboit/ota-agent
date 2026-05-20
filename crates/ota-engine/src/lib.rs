pub mod download;
pub mod install;
pub mod self_update;
pub mod verify;

use ota_state::OtaState;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("download error: {0}")]
    Download(#[from] download::DownloadError),
    #[error("verify error: {0}")]
    Verify(#[from] verify::VerifyError),
    #[error("install error: {0}")]
    Install(#[from] install::InstallError),
    #[error("self-update error: {0}")]
    SelfUpdate(#[from] self_update::SelfUpdateError),
    #[error("state error: {0}")]
    State(#[from] ota_state::StateError),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

pub struct OtaEngine {
    state_path: PathBuf,
    staging_dir: PathBuf,
    install_dir: PathBuf,
}

impl OtaEngine {
    pub fn new(state_path: PathBuf, staging_dir: PathBuf, install_dir: PathBuf) -> Self {
        Self {
            state_path,
            staging_dir,
            install_dir,
        }
    }

    pub fn default_paths() -> (PathBuf, PathBuf, PathBuf) {
        #[cfg(target_os = "linux")]
        {
            (
                PathBuf::from("/var/lib/ota-agent/state.json"),
                PathBuf::from("/var/lib/ota-agent/staging"),
                PathBuf::from("/opt/ota-agent"),
            )
        }
        #[cfg(target_os = "windows")]
        {
            (
                PathBuf::from(r"C:\ProgramData\ota-agent\state.json"),
                PathBuf::from(r"C:\ProgramData\ota-agent\staging"),
                PathBuf::from(r"C:\Program Files\ota-agent"),
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            (
                PathBuf::from("/tmp/ota-agent/state.json"),
                PathBuf::from("/tmp/ota-agent/staging"),
                PathBuf::from("/tmp/ota-agent"),
            )
        }
    }

    pub fn with_defaults() -> Self {
        let (state_path, staging_dir, install_dir) = Self::default_paths();
        Self::new(state_path, staging_dir, install_dir)
    }

    pub async fn run_app_update(
        &self,
        task_id: &str,
        download_url: &str,
        expected_sha256: &str,
        install_args: &str,
        progress_callback: impl Fn(u8),
    ) -> Result<(), EngineError> {
        // Download
        ota_state::save_state(
            &OtaState::Downloading {
                task_id: task_id.to_string(),
                progress: 0,
            },
            &self.state_path,
        )?;

        let archive_path = self.staging_dir.join(format!("{}.tar.gz", task_id));
        download::download_file(download_url, &archive_path, progress_callback).await?;

        // Verify
        ota_state::save_state(
            &OtaState::Verifying {
                task_id: task_id.to_string(),
            },
            &self.state_path,
        )?;

        verify::verify_sha256(&archive_path, expected_sha256)?;

        // Install
        ota_state::save_state(
            &OtaState::Installing {
                task_id: task_id.to_string(),
            },
            &self.state_path,
        )?;

        install::install_app(
            &archive_path,
            &self.staging_dir,
            &self.install_dir,
            install_args,
        )
        .await?;

        // Clean up
        let _ = tokio::fs::remove_file(&archive_path).await;
        ota_state::save_state(&OtaState::Idle, &self.state_path)?;

        Ok(())
    }

    pub async fn run_self_update(
        &self,
        task_id: &str,
        download_url: &str,
        expected_sha256: &str,
    ) -> Result<(), EngineError> {
        self.download_to_staging(task_id, download_url, expected_sha256, "core", "ota-core").await
    }

    /// Download a package, verify SHA256, extract to staging, and write a .flag file.
    /// The ota-service launcher watches for .flag files and performs atomic replacement.
    pub async fn download_to_staging(
        &self,
        task_id: &str,
        download_url: &str,
        expected_sha256: &str,
        target: &str,       // "core" or "ui"
        binary_name: &str,   // "ota-core" or "ota-ui"
    ) -> Result<(), EngineError> {
        // Download
        ota_state::save_state(
            &OtaState::Downloading {
                task_id: task_id.to_string(),
                progress: 0,
            },
            &self.state_path,
        )?;

        let archive_path = self.staging_dir.join("updates").join(format!("{}.tar.gz", task_id));
        download::download_file(download_url, &archive_path, |_| {}).await?;

        // Verify
        ota_state::save_state(
            &OtaState::Verifying {
                task_id: task_id.to_string(),
            },
            &self.state_path,
        )?;

        verify::verify_sha256(&archive_path, expected_sha256)?;

        // Extract to staging/<target>/
        self_update::stage_update_to(&archive_path, &self.staging_dir, target)
            .await
            .map_err(|e| EngineError::SelfUpdate(e))?;

        // Write .flag file to signal ota-service that update is ready
        let flag_path = self.staging_dir.join(target).join(format!("{}.flag", binary_name));
        tokio::fs::write(&flag_path, "").await?;

        ota_state::save_state(
            &OtaState::UpdateStaged {
                task_id: task_id.to_string(),
                target: target.to_string(),
            },
            &self.state_path,
        )?;

        tracing::info!(
            task_id,
            target,
            flag = %flag_path.display(),
            "update staged and flag written, waiting for ota-service to install"
        );

        // Clean up archive
        let _ = tokio::fs::remove_file(&archive_path).await;

        Ok(())
    }
}
