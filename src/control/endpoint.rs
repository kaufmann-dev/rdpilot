//! Where running apps listen, and how `rdpilot-mcp` finds them: one endpoint per app process,
//! reachable only by the same user on the same computer.

use std::io;
use std::path::PathBuf;

use interprocess::local_socket::Name;
#[cfg(unix)]
use interprocess::local_socket::{GenericFilePath, ToFsName as _};
#[cfg(windows)]
use interprocess::local_socket::{GenericNamespaced, ToNsName as _};

/// One app's endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// Socket file (Unix) or pipe name (Windows).
    pub address: PathBuf,
}

impl Endpoint {
    /// The endpoint of the app process `pid`.
    pub fn for_process(pid: u32) -> io::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self {
                address: directory()?.join(format!("{pid}.sock")),
            })
        }
        #[cfg(windows)]
        {
            Ok(Self {
                address: PathBuf::from(format!("{}{pid}", pipe_prefix())),
            })
        }
    }

    pub fn name(&self) -> io::Result<Name<'_>> {
        #[cfg(unix)]
        {
            self.address.as_path().to_fs_name::<GenericFilePath>()
        }
        #[cfg(windows)]
        {
            self.address.as_os_str().to_ns_name::<GenericNamespaced>()
        }
    }
}

/// The private folder holding the sockets, created with owner-only access.
#[cfg(unix)]
fn directory() -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};

    let directory = match runtime_directory() {
        Some(runtime) => runtime.join("rdpilot"),
        None => {
            let user = std::env::var("USER").unwrap_or_else(|_| "user".to_owned());
            std::env::temp_dir().join(format!("rdpilot-{user}"))
        }
    };
    match std::fs::DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let permissions = std::fs::metadata(&directory)?.permissions();
    if permissions.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is accessible to other users", directory.display()),
        ));
    }
    Ok(directory)
}

/// The user's runtime folder. Many AI agents start MCP servers without `XDG_RUNTIME_DIR`, so
/// without it the folder is looked up where systemd puts it, to find the same one as the app.
#[cfg(unix)]
fn runtime_directory() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt as _;

    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let user = std::fs::metadata("/proc/self").ok()?.uid();
            Some(PathBuf::from(format!("/run/user/{user}"))).filter(|dir| dir.is_dir())
        })
}

#[cfg(windows)]
fn pipe_prefix() -> String {
    let user: String = std::env::var("USERNAME")
        .unwrap_or_else(|_| "user".to_owned())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    format!("rdpilot-{user}-")
}

/// Endpoints of apps that may be running. Some may be left over from crashed apps.
pub fn discover() -> Vec<Endpoint> {
    #[cfg(unix)]
    {
        let Ok(directory) = directory() else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return Vec::new();
        };
        let mut found: Vec<Endpoint> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "sock")
            })
            .map(|address| Endpoint { address })
            .collect();
        found.sort_by(|a, b| a.address.cmp(&b.address));
        found
    }
    #[cfg(windows)]
    {
        let prefix = pipe_prefix();
        let Ok(entries) = std::fs::read_dir(r"\\.\pipe\") else {
            return Vec::new();
        };
        let mut found: Vec<Endpoint> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with(&prefix))
            .map(|name| Endpoint {
                address: PathBuf::from(name),
            })
            .collect();
        found.sort_by(|a, b| a.address.cmp(&b.address));
        found
    }
}

/// Removes a socket file nobody listens on any more (Unix only; pipes vanish by themselves).
pub fn remove_stale(endpoint: &Endpoint) {
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(&endpoint.address);
    }
    #[cfg(windows)]
    {
        let _ = endpoint;
    }
}
