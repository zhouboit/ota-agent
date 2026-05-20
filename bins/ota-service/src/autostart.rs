use std::path::Path;
use thiserror::Error;

#[cfg(target_os = "windows")]
const REGISTRY_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const VALUE_NAME: &str = "OtaAgent";

#[derive(Debug, Error)]
pub enum AutostartError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[cfg(target_os = "windows")]
    #[error("registry error: {0}")]
    Registry(String),
}

/// Register ota-service to auto-start on Windows boot via HKLM Run key.
/// Requires administrator privileges.
#[cfg(target_os = "windows")]
pub fn register_autostart(exe_path: &Path) -> Result<(), AutostartError> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_SET_VALUE, KEY_WRITE};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_LOCAL_MACHINE);
    let (key, _) = hkcu
        .create_subkey_with_flags(REGISTRY_KEY, KEY_SET_VALUE | KEY_WRITE)
        .map_err(|e| AutostartError::Registry(e.to_string()))?;

    let exe = exe_path.to_string_lossy().to_string();
    key.set_value(VALUE_NAME, &exe)
        .map_err(|e| AutostartError::Registry(e.to_string()))?;

    tracing::info!(
        key = REGISTRY_KEY,
        name = VALUE_NAME,
        path = %exe_path.display(),
        "registered auto-start"
    );
    Ok(())
}

/// Remove ota-service from Windows auto-start.
#[cfg(target_os = "windows")]
pub fn unregister_autostart() -> Result<(), AutostartError> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_SET_VALUE, KEY_WRITE};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hkcu
        .open_subkey_with_flags(REGISTRY_KEY, KEY_SET_VALUE | KEY_WRITE)
        .map_err(|e| AutostartError::Registry(e.to_string()))?;

    key.delete_value(VALUE_NAME)
        .map_err(|e| AutostartError::Registry(e.to_string()))?;

    tracing::info!(key = REGISTRY_KEY, name = VALUE_NAME, "unregistered auto-start");
    Ok(())
}

/// Check if ota-service is registered for auto-start on Windows.
#[cfg(target_os = "windows")]
pub fn is_registered() -> Result<bool, AutostartError> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hkcu
        .open_subkey_with_flags(REGISTRY_KEY, KEY_QUERY_VALUE | KEY_READ)
        .map_err(|e| AutostartError::Registry(e.to_string()))?;

    match key.get_value::<String, _>(VALUE_NAME) {
        Ok(path) => {
            tracing::info!(path, "auto-start already registered");
            Ok(true)
        }
        Err(e) => {
            // ERROR_FILE_NOT_FOUND = 2
            if e.raw_os_error() == Some(2) {
                tracing::info!("auto-start not registered");
                Ok(false)
            } else {
                Err(AutostartError::Registry(e.to_string()))
            }
        }
    }
}

/// No-op stub for non-Windows platforms.
#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn register_autostart(_exe_path: &Path) -> Result<(), AutostartError> {
    println!("Auto-start registration is only supported on Windows.");
    println!("On Linux, use: sudo cp deploy/ota-agent.service /etc/systemd/system/ && sudo systemctl enable ota-agent");
    Ok(())
}

#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn unregister_autostart() -> Result<(), AutostartError> {
    println!("Auto-start unregistration is only supported on Windows.");
    println!("On Linux, use: sudo systemctl disable ota-agent");
    Ok(())
}

#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn is_registered() -> Result<bool, AutostartError> {
    Ok(false)
}
