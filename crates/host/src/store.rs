//! Files the daemon keeps: configuration, identity and paired devices.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use niri_pocket_proto::{
    DEFAULT_PORT,
    identity::{Fingerprint, write_private},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// UDP port for connections; discovery uses the next one.
    pub port: u16,
    /// Shown in the app. Defaults to the host name.
    pub name: Option<String>,
    /// Command that locks the session. Defaults to the first known locker found.
    pub lock: Option<Vec<String>>,
    /// Press keys through /dev/uinput if permitted, which niri's own shortcuts need.
    pub uinput: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { port: DEFAULT_PORT, name: None, lock: None, uinput: true }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("in {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    pub fn host_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| {
            rustix::system::uname().nodename().to_string_lossy().trim().to_string()
        })
    }
}

fn xdg(variable: &str, fallback: &str) -> Result<PathBuf> {
    let base = match std::env::var_os(variable) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(fallback),
    };
    Ok(base.join("niri-pocket"))
}

pub fn config_path() -> Result<PathBuf> {
    Ok(xdg("XDG_CONFIG_HOME", ".config")?.join("config.toml"))
}

pub fn data_dir() -> Result<PathBuf> {
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn control_socket() -> Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    Ok(PathBuf::from(dir).join("niri-pocket.sock"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub fingerprint: String,
    pub name: String,
}

/// Phones allowed to control this desktop.
#[derive(Debug)]
pub struct Devices {
    path: PathBuf,
    devices: Vec<Device>,
}

impl Devices {
    /// Unlike the config, a damaged list is an error: silently starting empty would
    /// drop every pairing on the next write.
    pub fn load(path: &Path) -> Result<Self> {
        let devices = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is damaged", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        Ok(Self { path: path.into(), devices })
    }

    pub fn list(&self) -> &[Device] {
        &self.devices
    }

    pub fn name_of(&self, fingerprint: Fingerprint) -> Option<&str> {
        let hex = fingerprint.to_hex();
        self.devices.iter().find(|d| d.fingerprint == hex).map(|d| d.name.as_str())
    }

    pub fn add(&mut self, fingerprint: Fingerprint, name: &str) -> Result<()> {
        let fingerprint = fingerprint.to_hex();
        self.devices.retain(|d| d.fingerprint != fingerprint);
        self.devices.push(Device { fingerprint, name: name.into() });
        self.save()
    }

    /// Remove devices whose name or fingerprint prefix is `which`.
    pub fn remove(&mut self, which: &str) -> Result<Vec<Device>> {
        let matches =
            |d: &Device| d.name == which || (which.len() >= 6 && d.fingerprint.starts_with(which));
        let (gone, kept) = self.devices.drain(..).partition(matches);
        self.devices = kept;
        self.save()?;
        Ok(gone)
    }

    fn save(&self) -> Result<()> {
        write_private(&self.path, &serde_json::to_vec_pretty(&self.devices)?)
            .with_context(|| format!("writing {}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_persist_and_can_be_removed() {
        let path = std::env::temp_dir().join(format!("niri-pocket-devices-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let (a, b) = (Fingerprint([1; 32]), Fingerprint([2; 32]));
        let mut devices = Devices::load(&path).unwrap();
        devices.add(a, "pixel").unwrap();
        devices.add(b, "tablet").unwrap();
        devices.add(a, "pixel 10a").unwrap();
        let mut devices = Devices::load(&path).unwrap();
        assert_eq!(devices.name_of(a), Some("pixel 10a"));
        assert_eq!(devices.list().len(), 2);
        assert!(devices.remove("02").unwrap().is_empty(), "short prefixes must not match");
        assert_eq!(devices.remove("020202").unwrap().len(), 1);
        assert_eq!(Devices::load(&path).unwrap().name_of(b), None);
        std::fs::write(&path, "{").unwrap();
        assert!(Devices::load(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn config_typos_are_reported() {
        assert!(toml::from_str::<Config>("prot = 1").is_err());
        assert_eq!(toml::from_str::<Config>("").unwrap().port, DEFAULT_PORT);
    }
}
