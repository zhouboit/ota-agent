use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InstallError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("archive extraction error: {0}")]
    Extraction(String),
}

pub async fn install_app(
    archive_path: &Path,
    staging_dir: &Path,
    install_dir: &Path,
    _install_args: &str,
) -> Result<(), InstallError> {
    // Extract archive to staging
    let extract_dir = staging_dir.join("extract");
    if extract_dir.exists() {
        tokio::fs::remove_dir_all(&extract_dir).await?;
    }
    tokio::fs::create_dir_all(&extract_dir).await?;

    extract_tar_gz(archive_path, &extract_dir)?;

    // Atomic replacement: rename old to .old, then move new into place
    if install_dir.exists() {
        let old_path = install_dir.with_extension("old");
        // Remove previous .old if exists
        if old_path.exists() {
            tokio::fs::remove_dir_all(&old_path).await?;
        }
        tokio::fs::rename(install_dir, &old_path).await?;
    }

    tokio::fs::rename(&extract_dir, install_dir).await?;

    tracing::info!(dir = %install_dir.display(), "app installed successfully");
    Ok(())
}

fn extract_tar_gz(archive_path: &Path, dest: &Path) -> Result<(), InstallError> {
    let file = std::fs::File::open(archive_path)?;
    let gz_decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(gz_decoder);

    archive
        .unpack(dest)
        .map_err(|e| InstallError::Extraction(e.to_string()))?;

    Ok(())
}
