use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;
use tracing;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum OtaState {
    Idle,
    Downloading { task_id: String, progress: u8 },
    Verifying { task_id: String },
    Installing { task_id: String },
    SelfUpgradingStaging { task_id: String },
    SelfUpgradingExecuting { task_id: String },
    UpdateStaged { task_id: String, target: String },
    Rollback { task_id: String, reason: String },
}

impl Default for OtaState {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Debug, Error)]
pub enum StateError {
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

pub fn default_state_path() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        PathBuf::from("/var/lib/ota-agent/state.json")
    }
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(r"C:\ProgramData\ota-agent\state.json")
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        PathBuf::from("/tmp/ota-agent/state.json")
    }
}

pub fn save_state(state: &OtaState, path: &Path) -> Result<(), StateError> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;

    let json = serde_json::to_vec_pretty(state)?;
    let tmp_path = path.with_extension("json.tmp");

    let mut file = fs::File::create(&tmp_path)?;
    io::Write::write_all(&mut file, &json)?;
    file.sync_all()?;

    fs::rename(&tmp_path, path)?;

    tracing::debug!(state = ?state, "saved ota state to disk");
    Ok(())
}

pub fn load_state(path: &Path) -> Result<OtaState, StateError> {
    if !path.exists() {
        tracing::debug!("state file not found, returning Idle");
        return Ok(OtaState::default());
    }

    let data = fs::read_to_string(path)?;
    let state: OtaState = serde_json::from_str(&data)?;

    tracing::debug!(state = ?state, "loaded ota state from disk");
    Ok(state)
}

pub fn reset_state(path: &Path) -> Result<(), StateError> {
    save_state(&OtaState::Idle, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::NamedTempFile;

    #[test]
    fn test_save_and_load_idle() {
        let tmp = NamedTempFile::new().unwrap();
        let path = tmp.path().to_path_buf();

        save_state(&OtaState::Idle, &path).unwrap();
        let loaded = load_state(&path).unwrap();
        assert_eq!(loaded, OtaState::Idle);
    }

    #[test]
    fn test_save_and_load_downloading() {
        let tmp = NamedTempFile::new().unwrap();
        let path = tmp.path().to_path_buf();

        let state = OtaState::Downloading {
            task_id: "task-123".to_string(),
            progress: 50,
        };
        save_state(&state, &path).unwrap();
        let loaded = load_state(&path).unwrap();
        assert_eq!(loaded, state);
    }

    #[test]
    fn test_load_missing_file_returns_idle() {
        let loaded = load_state(Path::new("/nonexistent/state.json")).unwrap();
        assert_eq!(loaded, OtaState::Idle);
    }

    #[test]
    fn test_corrupt_file_returns_idle_on_retry() {
        let tmp = NamedTempFile::new().unwrap();
        let path = tmp.path().to_path_buf();
        std::fs::write(&path, "not valid json").unwrap();

        let result = load_state(&path);
        assert!(result.is_err());
    }
}
