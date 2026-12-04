//! Short-lived utility process: no tracking, overlay or SteamVR launch.
use crate::protocol::Failure;
use libloading::Library;
use raphii_openvr_rs::raw;
use serde_json::{Value, json};
use std::{
    ffi::{CString, OsString},
    path::Path,
};

const KEY: &str = "com.pico4u.vsleep.desktop";

fn error(e: impl ToString) -> Failure {
    Failure::new("autolaunch_failed", e)
}

fn manifest(exe: &Path) -> Result<Value, Failure> {
    if !exe.is_absolute() {
        return Err(error("Application path must be absolute"));
    }
    Ok(json!({ "source": "builtin", "applications": [{
        "app_key": KEY, "launch_type": "binary",
        "binary_path_windows": exe.to_str().ok_or_else(|| error("Invalid executable path"))?,
        "is_dashboard_overlay": true,
        "strings": { "en_us": { "name": "PICO 4 Ultra V-Sleep Tool" } }
    }] }))
}

struct Utility {
    apps: raw::VR_IVRApplications_FnTable,
    shutdown: unsafe extern "C" fn(),
    _library: Library,
}
impl Drop for Utility {
    fn drop(&mut self) {
        unsafe { (self.shutdown)() };
    }
}

impl Utility {
    fn connect() -> Result<Self, Failure> {
        let path = std::env::current_exe()
            .map_err(error)?
            .with_file_name("openvr_api.dll");
        // Utility needs IVRApplications only. Context also requires IVRSystem,
        // which is not guaranteed in Utility mode.
        unsafe {
            let library = Library::new(path).map_err(error)?;
            type Init = unsafe extern "C" fn(*mut i32, i32, *const std::ffi::c_char) -> u32;
            let init = *library.get::<Init>(b"VR_InitInternal2\0").map_err(error)?;
            let shutdown = *library
                .get::<unsafe extern "C" fn()>(b"VR_ShutdownInternal\0")
                .map_err(error)?;
            let mut code = 0;
            init(
                &mut code,
                raw::EVRApplicationType::VRApplication_Utility.0,
                std::ptr::null(),
            );
            if code != 0 {
                return Err(error(format!(
                    "OpenVR initialization error {code}; SteamVR must be installed"
                )));
            }
            match crate::openvr::table(&library, raw::IVRApplications_Version) {
                Ok(apps) => Ok(Self {
                    apps,
                    shutdown,
                    _library: library,
                }),
                Err(e) => {
                    shutdown();
                    Err(e)
                }
            }
        }
    }
}

fn check(code: i32) -> Result<(), Failure> {
    if code == 0 {
        Ok(())
    } else {
        Err(error(format!("OpenVR applications error {code}")))
    }
}

pub fn run(args: &[OsString]) -> Result<bool, Failure> {
    if args.len() != 3 {
        return Err(error("Expected operation, manifest and executable paths"));
    }
    let operation = args[0].to_str().ok_or_else(|| error("Invalid operation"))?;
    if !matches!(operation, "get" | "enable" | "disable") {
        return Err(error("Invalid operation"));
    }
    let utility = Utility::connect()?;
    let apps = &utility.apps;
    let key = CString::new(KEY).map_err(error)?;
    let installed = unsafe {
        apps.IsApplicationInstalled
            .ok_or_else(|| error("IsApplicationInstalled unavailable"))?(
            key.as_ptr().cast_mut()
        )
    };
    if operation == "enable" {
        let exe = Path::new(&args[2]);
        if !exe.is_file() {
            return Err(error("Application executable does not exist"));
        }
        let path = Path::new(&args[1]);
        if !path.is_absolute() {
            return Err(error("Manifest path must be absolute"));
        }
        let content = serde_json::to_vec_pretty(&manifest(exe)?).map_err(error)?;
        std::fs::create_dir_all(
            path.parent()
                .ok_or_else(|| error("Invalid manifest path"))?,
        )
        .map_err(error)?;
        std::fs::write(path, content).map_err(error)?;
        let path = CString::new(
            path.to_str()
                .ok_or_else(|| error("Invalid manifest path"))?,
        )
        .map_err(error)?;
        unsafe {
            check(
                apps.AddApplicationManifest
                    .ok_or_else(|| error("AddApplicationManifest unavailable"))?(
                    path.as_ptr().cast_mut(),
                    false,
                )
                .0,
            )?;
        }
    } else if !installed {
        return Ok(false);
    }
    if operation != "get" {
        unsafe {
            check(
                apps.SetApplicationAutoLaunch
                    .ok_or_else(|| error("SetApplicationAutoLaunch unavailable"))?(
                    key.as_ptr().cast_mut(),
                    operation == "enable",
                )
                .0,
            )?;
        }
    }
    let actual = unsafe {
        apps.GetApplicationAutoLaunch
            .ok_or_else(|| error("GetApplicationAutoLaunch unavailable"))?(
            key.as_ptr().cast_mut()
        )
    };
    if operation != "get" && actual != (operation == "enable") {
        return Err(error(
            "SteamVR did not retain the requested auto-launch setting",
        ));
    }
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_targets_desktop_app_and_preserves_unicode_paths() {
        let exe = std::env::temp_dir().join("PICO 工具").join("app.exe");
        let value = manifest(&exe).unwrap();
        let app = &value["applications"][0];
        assert_eq!(app["binary_path_windows"], exe.to_str().unwrap());
        assert_eq!(app["is_dashboard_overlay"], true);
        assert_eq!(app["launch_type"], "binary");
        assert_eq!(value["applications"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn rejects_relative_executable_and_invalid_arguments() {
        assert!(manifest(Path::new("app.exe")).is_err());
        assert!(run(&[]).is_err());
        assert!(run(&["unknown".into(), "manifest".into(), "exe".into()]).is_err());
    }
}
