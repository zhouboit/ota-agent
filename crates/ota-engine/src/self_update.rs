use std::path::Path;
use std::process::Stdio;
use thiserror::Error;
use tokio::process::Command;

#[derive(Debug, Error)]
pub enum SelfUpdateError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("extraction error: {0}")]
    Extraction(String),
    #[error("failed to spawn updater process: {0}")]
    SpawnError(String),
}

pub async fn stage_update(archive_path: &Path, staging_dir: &Path) -> Result<(), SelfUpdateError> {
    stage_update_to(archive_path, staging_dir, "self-update").await
}

pub async fn stage_update_to(
    archive_path: &Path,
    staging_dir: &Path,
    target_subdir: &str,
) -> Result<(), SelfUpdateError> {
    let stage_dir = staging_dir.join(target_subdir);
    if stage_dir.exists() {
        tokio::fs::remove_dir_all(&stage_dir).await?;
    }
    tokio::fs::create_dir_all(&stage_dir).await?;

    // Extract archive
    let file = std::fs::File::open(archive_path)?;
    let gz_decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(gz_decoder);
    archive
        .unpack(&stage_dir)
        .map_err(|e| SelfUpdateError::Extraction(e.to_string()))?;

    tracing::info!(dir = %stage_dir.display(), "update staged successfully");
    Ok(())
}

pub fn spawn_updater(
    core_pid: i32,
    staging_dir: &Path,
    install_dir: &Path,
) -> Result<(), SelfUpdateError> {
    let updater_bin = staging_dir.join("self-update").join("updater.bin");
    if !updater_bin.exists() {
        return Err(SelfUpdateError::SpawnError(format!(
            "updater binary not found at {}",
            updater_bin.display()
        )));
    }

    let status = Command::new(&updater_bin)
        .arg("--core-pid")
        .arg(core_pid.to_string())
        .arg("--ui-pid")
        .arg("0")
        .arg("--staging-dir")
        .arg(staging_dir)
        .arg("--install-dir")
        .arg(install_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| SelfUpdateError::SpawnError(e.to_string()))?;

    tracing::info!(pid = status.id(), "updater process spawned");
    Ok(())
}
