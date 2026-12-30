//! Wire protocol, identity and pairing shared by the niri-pocket host and app.

pub mod discovery;
pub mod frame;
pub mod identity;
pub mod message;
pub mod pairing;

/// ALPN protocol id. Bump the suffix on incompatible wire changes.
pub const ALPN: &[u8] = b"niri-pocket/1";

/// Default UDP port, used for both QUIC (this port) and discovery (this port + 1).
pub const DEFAULT_PORT: u16 = 47820;
pub const DISCOVERY_PORT: u16 = DEFAULT_PORT + 1;
