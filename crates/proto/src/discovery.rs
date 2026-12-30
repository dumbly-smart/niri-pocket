//! LAN discovery: the app broadcasts a probe and every host answers it directly.
//!
//! Replies are unicast, so the phone needs no multicast lock. Nothing here is
//! trusted: a reply only says where a host might be, and the QUIC handshake then
//! checks its key.

use serde::{Deserialize, Serialize};

use crate::identity::Fingerprint;

const PROBE: &[u8] = b"niri-pocket?1";
const REPLY_MAGIC: &[u8] = b"niri-pocket!1";
pub const MAX_DATAGRAM: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    pub host_name: String,
    pub port: u16,
    pub fingerprint: Fingerprint,
    /// Whether the host is currently accepting a pairing code.
    pub pairing: bool,
}

pub fn probe() -> Vec<u8> {
    PROBE.to_vec()
}

pub fn is_probe(datagram: &[u8]) -> bool {
    datagram == PROBE
}

pub fn encode(announcement: &Announcement) -> Vec<u8> {
    let mut out = REPLY_MAGIC.to_vec();
    out.extend(postcard::to_stdvec(announcement).expect("announcement always serializes"));
    out
}

pub fn decode(datagram: &[u8]) -> Option<Announcement> {
    postcard::from_bytes(datagram.strip_prefix(REPLY_MAGIC)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcements_round_trip() {
        let a = Announcement {
            host_name: "desk".into(),
            port: 47820,
            fingerprint: Fingerprint([7; 32]),
            pairing: true,
        };
        let wire = encode(&a);
        assert!(wire.len() <= MAX_DATAGRAM);
        assert_eq!(decode(&wire), Some(a));
    }

    #[test]
    fn foreign_datagrams_are_ignored() {
        assert!(!is_probe(b"hello"));
        assert_eq!(decode(b""), None);
        assert_eq!(decode(b"niri-pocket!1"), None);
        assert_eq!(decode(&[0xff; 64]), None);
    }
}
