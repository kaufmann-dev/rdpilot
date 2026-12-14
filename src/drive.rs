//! The shared folder: a local folder the remote computer sees as `\\tsclient\rdpilot`, for
//! moving files in both directions.

use std::path::{Path, PathBuf};

use ironrdp_rdpdr::RdpdrBackendFactory;

use crate::profile::Profile;

/// Drive name on the remote computer (at most seven characters).
pub const DRIVE_NAME: &str = "rdpilot";
/// The folder as the remote computer sees it.
pub const REMOTE_PATH: &str = r"\\tsclient\rdpilot";
const DEVICE_ID: u32 = 1;

/// The local folder shared with a connection, created if needed.
pub fn folder_for(profile: &Profile) -> Result<PathBuf, String> {
    let dirs =
        directories::ProjectDirs::from("dev", "kaufmann", "rdpilot").ok_or("no data folder")?;
    folder_in(&dirs.data_dir().join("shared"), profile)
}

/// The shared folder below `base`, named after the connection.
pub fn folder_in(base: &Path, profile: &Profile) -> Result<PathBuf, String> {
    let name: String = profile
        .display_name()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = name.trim().trim_matches('.').to_owned();
    let folder = base.join(if name.is_empty() {
        profile.id.clone()
    } else {
        name
    });
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("could not create {}: {error}", folder.display()))?;
    Ok(folder)
}

/// The device redirection backend announcing `folder` as the `rdpilot` drive.
pub fn factory(folder: &Path) -> Result<Box<dyn RdpdrBackendFactory + Send>, String> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let base = folder
            .to_str()
            .ok_or("the shared folder's path is not valid Unicode")?
            .to_owned();
        Ok(Box::new(
            ironrdp_rdpdr_native::backend::NixRdpdrBackendFactory::new(base)
                .with_drive(DEVICE_ID, DRIVE_NAME.to_owned()),
        ))
    }
    #[cfg(windows)]
    {
        let drive =
            ironrdp_rdpdr_native::RedirectedDrive::new(DEVICE_ID, DRIVE_NAME, folder, false)
                .map_err(|error| format!("cannot share {}: {error}", folder.display()))?;
        Ok(Box::new(
            ironrdp_rdpdr_native::WindowsRdpdrBackendFactory::new(drive),
        ))
    }
}

/// Opens the folder in the system's file manager.
pub fn reveal(folder: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(error) = std::process::Command::new(program).arg(folder).spawn() {
        tracing::warn!(%error, "could not open the shared folder");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_is_named_after_the_connection() {
        let base = tempfile::tempdir().unwrap();
        let profile = Profile {
            name: "Work PC: main/office".into(),
            ..Profile::default()
        };
        let folder = folder_in(base.path(), &profile).unwrap();
        assert_eq!(folder.file_name().unwrap(), "Work PC_ main_office");
        assert!(folder.is_dir());
    }

    #[test]
    fn the_drive_is_announced() {
        let base = tempfile::tempdir().unwrap();
        let product = factory(base.path()).unwrap().build_rdpdr_backend().unwrap();
        let drives = product.initial_drives();
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].name(), DRIVE_NAME);
    }
}
