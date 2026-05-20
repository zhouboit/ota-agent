pub mod process_manager;
pub mod update_watcher;

use std::path::PathBuf;

pub fn default_install_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        PathBuf::from("/opt/ota-agent")
    }
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(r"C:\Program Files\ota-agent")
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        PathBuf::from("/usr/local/lib/ota-agent")
    }
}

pub fn default_staging_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        PathBuf::from("/var/lib/ota-agent/staging")
    }
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(r"C:\ProgramData\ota-agent\staging")
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        PathBuf::from("/tmp/ota-agent/staging")
    }
}
