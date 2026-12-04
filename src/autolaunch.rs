use crate::steamvr::{helper_path, protocol::Failure};
use std::{process::Stdio, time::Duration};
use tauri::{AppHandle, Manager, State};
use tokio::{process::Command, sync::Mutex, time::timeout};

#[derive(Default)]
pub struct AutoLaunch(Mutex<()>);

/// SteamVR owns this setting; do not mirror it in AppConfig and risk stale values.
#[tauri::command]
pub async fn steamvr_autolaunch(
    app: AppHandle,
    state: State<'_, AutoLaunch>,
    enabled: Option<bool>,
) -> Result<bool, Failure> {
    let _guard = state.0.lock().await;
    let manifest = app
        .path()
        .app_config_dir()
        .map_err(|e| Failure::new("autolaunch_failed", e))?
        .join("steamvr.vrmanifest");
    let exe = std::env::current_exe().map_err(|e| Failure::new("autolaunch_failed", e))?;
    let mut command = Command::new(helper_path()?);
    command
        .args([
            "--autolaunch",
            match enabled {
                Some(true) => "enable",
                Some(false) => "disable",
                None => "get",
            },
        ])
        .arg(manifest)
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let output = timeout(Duration::from_secs(10), command.output())
        .await
        .map_err(|_| {
            Failure::new(
                "autolaunch_failed",
                "OpenVR request timed out (10s); refresh to check the saved state",
            )
        })?
        .map_err(|e| Failure::new("autolaunch_failed", e))?;
    if !output.status.success() {
        return Err(Failure::new(
            "autolaunch_failed",
            format!("Helper exited: {}", output.status),
        ));
    }
    serde_json::from_slice::<Result<bool, Failure>>(&output.stdout)
        .map_err(|e| Failure::new("autolaunch_failed", e))?
}
