//! Saved connections, their passwords in the OS keychain, and trusted server certificates.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::screenshot::ScreenshotLimits;

const KEYCHAIN_SERVICE: &str = "rdpilot";
const PROFILES_FILE: &str = "profiles.toml";
const KNOWN_HOSTS_FILE: &str = "known_hosts.toml";

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("could not read or write {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path} is damaged: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("keychain: {0}")]
    Keychain(String),
}

/// How the client authenticates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// Network Level Authentication (CredSSP) over TLS.
    #[default]
    Nla,
    /// TLS without NLA: the credentials go to the Windows logon screen.
    Tls,
}

impl Security {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nla => "NLA",
            Self::Tls => "TLS",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub security: Security,
    /// Windows keyboard layout identifier of the remote session, such as 0x0407 for German.
    #[serde(default = "default_keyboard_layout")]
    pub keyboard_layout: u32,
    #[serde(default = "default_true")]
    pub share_folder: bool,
    #[serde(default = "default_true")]
    pub remember_password: bool,
    /// Keeps the remote desktop at `desktop_size` and Windows at 100 % instead of following
    /// the window, so agent screenshots need no scaling.
    #[serde(default)]
    pub fixed_size: bool,
    /// Width and height of the remote desktop while `fixed_size` is on.
    #[serde(default = "default_desktop_size")]
    pub desktop_size: [u16; 2],
}

fn default_port() -> u16 {
    3389
}

fn default_true() -> bool {
    true
}

/// The largest screenshot `rdpilot-mcp` sends by default, so such a desktop is never scaled.
fn default_desktop_size() -> [u16; 2] {
    let limits = ScreenshotLimits::default();
    let side = |value: u32| u16::try_from(value).unwrap_or(u16::MAX);
    [side(limits.max_long), side(limits.max_short)]
}

/// The keyboard layout matching the system language: German for German locales, US otherwise.
pub fn default_keyboard_layout() -> u32 {
    let locale = sys_locale::get_locale()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if locale.starts_with("de-ch") || locale.starts_with("de_ch") {
        0x0807
    } else if locale.starts_with("de-at") || locale.starts_with("de_at") {
        0x0C07
    } else if locale.starts_with("de") {
        0x0407
    } else {
        0x0409
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            host: String::new(),
            port: default_port(),
            domain: String::new(),
            username: String::new(),
            security: Security::default(),
            keyboard_layout: default_keyboard_layout(),
            share_folder: true,
            remember_password: true,
            fixed_size: false,
            desktop_size: default_desktop_size(),
        }
    }
}

impl Profile {
    /// `host:port`, the key for certificate pins.
    pub fn endpoint(&self) -> String {
        if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// The name shown in lists and window titles.
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.host
        } else {
            &self.name
        }
    }

    fn keychain_entry(&self) -> Result<keyring::Entry, ProfileError> {
        keyring::Entry::new(KEYCHAIN_SERVICE, &self.id)
            .map_err(|e| ProfileError::Keychain(e.to_string()))
    }

    /// The saved password, if any.
    pub fn load_password(&self) -> Option<String> {
        self.keychain_entry().ok()?.get_password().ok()
    }

    pub fn save_password(&self, password: &str) -> Result<(), ProfileError> {
        self.keychain_entry()?
            .set_password(password)
            .map_err(|e| ProfileError::Keychain(e.to_string()))
    }

    pub fn forget_password(&self) {
        if let Ok(entry) = self.keychain_entry() {
            let _ = entry.delete_credential();
        }
    }
}

fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{nanos:x}")
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ProfilesFile {
    #[serde(default, rename = "profile")]
    profiles: Vec<Profile>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct KnownHostsFile {
    /// `host:port` → SHA-256 of the certificate (lowercase hex).
    #[serde(default)]
    hosts: BTreeMap<String, String>,
}

/// Settings stored in the user's configuration folder.
#[derive(Clone, Debug)]
pub struct Store {
    directory: PathBuf,
}

impl Store {
    /// The per-user configuration folder.
    pub fn default_location() -> Option<Self> {
        let dirs = directories::ProjectDirs::from("dev", "kaufmann", "rdpilot")?;
        Some(Self::at(dirs.config_dir()))
    }

    pub fn at(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    fn read<T: for<'de> Deserialize<'de> + Default>(&self, file: &str) -> Result<T, ProfileError> {
        let path = self.directory.join(file);
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|e| ProfileError::Parse {
                path,
                message: e.to_string(),
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
            Err(source) => Err(ProfileError::Io { path, source }),
        }
    }

    fn write<T: Serialize>(&self, file: &str, value: &T) -> Result<(), ProfileError> {
        let path = self.directory.join(file);
        let io_error = |source| ProfileError::Io {
            path: path.clone(),
            source,
        };
        fs::create_dir_all(&self.directory).map_err(io_error)?;
        let text = toml::to_string_pretty(value).map_err(|e| ProfileError::Parse {
            path: path.clone(),
            message: e.to_string(),
        })?;
        write_atomically(&path, text.as_bytes()).map_err(io_error)
    }

    pub fn profiles(&self) -> Result<Vec<Profile>, ProfileError> {
        Ok(self.read::<ProfilesFile>(PROFILES_FILE)?.profiles)
    }

    /// Changes the saved connections and returns them all. They are read again first, so that what
    /// another window saved is kept and a damaged file is reported instead of overwritten.
    pub fn update_profiles(
        &self,
        change: impl FnOnce(&mut Vec<Profile>),
    ) -> Result<Vec<Profile>, ProfileError> {
        let mut profiles = self.profiles()?;
        change(&mut profiles);
        self.save_profiles(&profiles)?;
        Ok(profiles)
    }

    pub fn save_profiles(&self, profiles: &[Profile]) -> Result<(), ProfileError> {
        self.write(
            PROFILES_FILE,
            &ProfilesFile {
                profiles: profiles.to_vec(),
            },
        )
    }

    /// The pinned certificate fingerprint of an endpoint.
    pub fn pinned_certificate(&self, endpoint: &str) -> Option<String> {
        self.read::<KnownHostsFile>(KNOWN_HOSTS_FILE)
            .ok()?
            .hosts
            .get(endpoint)
            .cloned()
    }

    pub fn pin_certificate(&self, endpoint: &str, fingerprint: &str) -> Result<(), ProfileError> {
        let mut known = self.read::<KnownHostsFile>(KNOWN_HOSTS_FILE)?;
        known
            .hosts
            .insert(endpoint.to_owned(), fingerprint.to_owned());
        self.write(KNOWN_HOSTS_FILE, &known)
    }
}

/// Writes through a temporary file so a crash never leaves a half-written file.
fn write_atomically(path: &Path, contents: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, contents)?;
    fs::rename(&temporary, path)
}

/// SHA-256 of a DER certificate as lowercase hex.
pub fn fingerprint(certificate_der: &[u8]) -> String {
    Sha256::digest(certificate_der)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A fingerprint in readable groups: `AB:CD:…`.
pub fn format_fingerprint(fingerprint: &str) -> String {
    fingerprint
        .as_bytes()
        .chunks(2)
        .map(|pair| String::from_utf8_lossy(pair).to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        assert!(store.profiles().unwrap().is_empty());
        let profile = Profile {
            name: "Work".into(),
            host: "pc.example.test".into(),
            domain: "CORP".into(),
            username: "david".into(),
            security: Security::Tls,
            keyboard_layout: 0x0407,
            fixed_size: true,
            desktop_size: [1280, 800],
            ..Profile::default()
        };
        store.save_profiles(std::slice::from_ref(&profile)).unwrap();
        assert_eq!(store.profiles().unwrap(), vec![profile]);
        let text = fs::read_to_string(dir.path().join(PROFILES_FILE)).unwrap();
        assert!(text.contains("security = \"tls\""));
        assert!(!text.contains("\npassword"));
    }

    #[test]
    fn updating_keeps_what_others_saved_and_damaged_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let [first, second] = ["first", "second"].map(|id| Profile {
            id: id.into(),
            ..Profile::default()
        });
        // Another window saved a connection that this one does not know.
        store.save_profiles(std::slice::from_ref(&first)).unwrap();
        let updated = store
            .update_profiles(|profiles| profiles.push(second.clone()))
            .unwrap();
        assert_eq!(updated, vec![first, second.clone()]);
        assert_eq!(store.profiles().unwrap(), updated);

        let path = dir.path().join(PROFILES_FILE);
        fs::write(&path, "[[profile]\nid = 1").unwrap();
        assert!(
            store
                .update_profiles(|profiles| profiles.push(second))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "[[profile]\nid = 1");
    }

    #[test]
    fn certificates_are_pinned_per_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        assert_eq!(store.pinned_certificate("pc:3389"), None);
        store.pin_certificate("pc:3389", "ab12").unwrap();
        assert_eq!(store.pinned_certificate("pc:3389").as_deref(), Some("ab12"));
        assert_eq!(store.pinned_certificate("pc:3390"), None);
    }

    #[test]
    fn endpoints_and_fingerprints() {
        let mut profile = Profile {
            host: "pc".into(),
            ..Profile::default()
        };
        assert_eq!(profile.endpoint(), "pc:3389");
        profile.host = "::1".into();
        assert_eq!(profile.endpoint(), "[::1]:3389");
        assert_eq!(fingerprint(b"abc").len(), 64);
        assert_eq!(format_fingerprint("ab12cd"), "AB:12:CD");
    }

    #[test]
    fn missing_fields_get_defaults() {
        let parsed: ProfilesFile =
            toml::from_str("[[profile]]\nid = \"1\"\nname = \"x\"\nhost = \"h\"\n").unwrap();
        assert_eq!(parsed.profiles[0].port, 3389);
        assert_eq!(parsed.profiles[0].security, Security::Nla);
        assert!(parsed.profiles[0].share_folder);
        assert!(!parsed.profiles[0].fixed_size);
        assert_eq!(parsed.profiles[0].desktop_size, [1920, 1080]);
    }
}
