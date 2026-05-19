use sha2::{Digest, Sha256};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VerifyError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SHA256 mismatch: expected {expected}, got {actual}")]
    Sha256Mismatch { expected: String, actual: String },
}

pub fn verify_sha256(file_path: &Path, expected_sha256: &str) -> Result<(), VerifyError> {
    let data = std::fs::read(file_path)?;
    let mut hasher = Sha256::new();
    hasher.update(&data);
    let result = format!("{:x}", hasher.finalize());

    let expected = expected_sha256.to_lowercase();
    let actual = result.to_lowercase();

    if actual != expected {
        return Err(VerifyError::Sha256Mismatch { expected, actual });
    }

    tracing::info!(path = %file_path.display(), "SHA256 verification passed");
    Ok(())
}
