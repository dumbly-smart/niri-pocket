use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};

use niri_pocket_proto::identity::{Fingerprint, write_private};
use serde::{Deserialize, Serialize};

const MAX_ADDRESSES: usize = 6;

/// A desktop this phone is paired with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub fingerprint: Fingerprint,
    pub name: String,
    /// Most recently working address first.
    pub addresses: Vec<SocketAddr>,
}

/// The paired desktops, kept in a small JSON file.
pub struct HostBook {
    path: PathBuf,
    hosts: Vec<Host>,
}

impl HostBook {
    pub fn load(path: &Path) -> Self {
        let hosts = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                log::error!("ignoring damaged {}: {e}", path.display());
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self { path: path.into(), hosts }
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    pub fn get(&self, fingerprint: Fingerprint) -> Option<&Host> {
        self.hosts.iter().find(|h| h.fingerprint == fingerprint)
    }

    /// Add a host, or refresh its name and move its addresses to the front.
    pub fn remember(&mut self, new: Host) {
        match self.hosts.iter_mut().find(|h| h.fingerprint == new.fingerprint) {
            Some(known) => {
                let mut addresses = new.addresses;
                addresses.extend(known.addresses.iter().copied());
                let mut seen = std::collections::HashSet::new();
                addresses.retain(|a| seen.insert(*a));
                addresses.truncate(MAX_ADDRESSES);
                let updated = Host { addresses, ..new };
                if *known == updated {
                    return;
                }
                *known = updated;
            }
            None => self.hosts.push(new),
        }
        self.save();
    }

    pub fn forget(&mut self, fingerprint: Fingerprint) {
        self.hosts.retain(|h| h.fingerprint != fingerprint);
        self.save();
    }

    fn save(&self) {
        let json = serde_json::to_vec_pretty(&self.hosts).expect("hosts always serialize");
        if let Err(e) = write_private(&self.path, &json) {
            log::error!("could not save {}: {e}", self.path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(id: u8, name: &str, addresses: &[&str]) -> Host {
        Host {
            fingerprint: Fingerprint([id; 32]),
            name: name.into(),
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
        }
    }

    #[test]
    fn remembers_hosts_and_prefers_the_latest_address() {
        let path = std::env::temp_dir().join(format!("niri-pocket-book-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut book = HostBook::load(&path);
        book.remember(host(1, "desk", &["10.0.0.1:1"]));
        book.remember(host(2, "laptop", &["10.0.0.9:1"]));
        book.remember(host(1, "desk2", &["10.0.0.2:1"]));
        let again = HostBook::load(&path);
        assert_eq!(
            again.hosts(),
            &[host(1, "desk2", &["10.0.0.2:1", "10.0.0.1:1"]), host(2, "laptop", &["10.0.0.9:1"])]
        );
        book.forget(Fingerprint([1; 32]));
        assert!(HostBook::load(&path).get(Fingerprint([1; 32])).is_none());
        std::fs::remove_file(path).unwrap();
    }
}
