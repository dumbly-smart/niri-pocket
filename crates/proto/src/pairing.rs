//! Pairing with a short code.
//!
//! The host shows a one-time code and the person types it into the app. Both run
//! SPAKE2 over the (not yet trusted) TLS connection, with both certificate
//! fingerprints bound into the exchange. Someone relaying the connection presents
//! different certificates, so the keys differ and confirmation fails; each attempt
//! tests a single guess, and the host allows only a few per code.

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::Rng;
use sha2::Sha256;
use spake2::{Ed25519Group, Identity as SpakeId, Password, Spake2};

use crate::identity::Fingerprint;

pub const CODE_DIGITS: usize = 6;
/// Wrong guesses allowed before the host discards a code.
pub const MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PairingError {
    #[error("the peer sent an invalid pairing message")]
    BadMessage,
    #[error("the code does not match")]
    WrongCode,
}

pub fn new_code() -> String {
    // `rand::rng` is a CSPRNG seeded from the operating system.
    format!(
        "{:0width$}",
        rand::rng().random_range(0..10u32.pow(CODE_DIGITS as u32)),
        width = CODE_DIGITS
    )
}

/// Keep only the digits, so "123 456" and "123-456" work.
pub fn normalize_code(input: &str) -> String {
    input.chars().filter(char::is_ascii_digit).collect()
}

fn ids(app: Fingerprint, host: Fingerprint) -> (SpakeId, SpakeId) {
    let tag = |role: &[u8], f: Fingerprint| SpakeId::new(&[b"niri-pocket/1 ", role, &f.0].concat());
    (tag(b"app ", app), tag(b"host ", host))
}

pub struct AppSide(Spake2<Ed25519Group>);
pub struct HostSide(Spake2<Ed25519Group>);

/// Keys that exist only if both sides used the same code and certificates.
pub struct Confirmation {
    app: [u8; 32],
    host: [u8; 32],
}

impl AppSide {
    pub fn start(code: &str, app: Fingerprint, host: Fingerprint) -> (Self, Vec<u8>) {
        let (a, b) = ids(app, host);
        let (state, message) = Spake2::<Ed25519Group>::start_a(&Password::new(code), &a, &b);
        (Self(state), message)
    }

    pub fn finish(self, host_message: &[u8]) -> Result<Confirmation, PairingError> {
        Confirmation::derive(self.0.finish(host_message))
    }
}

impl HostSide {
    pub fn start(code: &str, app: Fingerprint, host: Fingerprint) -> (Self, Vec<u8>) {
        let (a, b) = ids(app, host);
        let (state, message) = Spake2::<Ed25519Group>::start_b(&Password::new(code), &a, &b);
        (Self(state), message)
    }

    pub fn finish(self, app_message: &[u8]) -> Result<Confirmation, PairingError> {
        Confirmation::derive(self.0.finish(app_message))
    }
}

impl Confirmation {
    fn derive(key: Result<Vec<u8>, spake2::Error>) -> Result<Self, PairingError> {
        let hk = Hkdf::<Sha256>::new(None, &key.map_err(|_| PairingError::BadMessage)?);
        let tag = |label: &[u8]| {
            let mut k = [0; 32];
            hk.expand(label, &mut k).expect("32 bytes is a valid HKDF length");
            let mut mac = Hmac::<Sha256>::new_from_slice(&k).expect("HMAC takes any key length");
            mac.update(label);
            mac.finalize().into_bytes().into()
        };
        Ok(Self { app: tag(b"app confirms"), host: tag(b"host confirms") })
    }

    pub fn for_host(&self) -> [u8; 32] {
        self.app
    }

    pub fn for_app(&self) -> [u8; 32] {
        self.host
    }

    pub fn check_host(&self, tag: &[u8; 32]) -> Result<(), PairingError> {
        check(&self.host, tag)
    }

    pub fn check_app(&self, tag: &[u8; 32]) -> Result<(), PairingError> {
        check(&self.app, tag)
    }
}

fn check(expected: &[u8; 32], got: &[u8; 32]) -> Result<(), PairingError> {
    use subtle::ConstantTimeEq;
    if expected.ct_eq(got).into() { Ok(()) } else { Err(PairingError::WrongCode) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: Fingerprint = Fingerprint([1; 32]);
    const HOST: Fingerprint = Fingerprint([2; 32]);
    const EVE: Fingerprint = Fingerprint([3; 32]);

    fn exchange(
        app: (&str, Fingerprint, Fingerprint),
        host: (&str, Fingerprint, Fingerprint),
    ) -> (Confirmation, Confirmation) {
        let (a, to_host) = AppSide::start(app.0, app.1, app.2);
        let (h, to_app) = HostSide::start(host.0, host.1, host.2);
        (a.finish(&to_app).unwrap(), h.finish(&to_host).unwrap())
    }

    #[test]
    fn matching_code_confirms_both_ways() {
        let (a, h) = exchange(("123456", APP, HOST), ("123456", APP, HOST));
        assert_eq!(a.check_host(&h.for_app()), Ok(()));
        assert_eq!(h.check_app(&a.for_host()), Ok(()));
    }

    #[test]
    fn wrong_code_fails_both_ways() {
        let (a, h) = exchange(("123456", APP, HOST), ("123457", APP, HOST));
        assert_eq!(a.check_host(&h.for_app()), Err(PairingError::WrongCode));
        assert_eq!(h.check_app(&a.for_host()), Err(PairingError::WrongCode));
    }

    #[test]
    fn relayed_connection_fails_even_with_the_right_code() {
        // The app sees Eve's certificate, the host sees Eve's certificate.
        let (a, h) = exchange(("123456", APP, EVE), ("123456", EVE, HOST));
        assert!(a.check_host(&h.for_app()).is_err());
        assert!(h.check_app(&a.for_host()).is_err());
    }

    #[test]
    fn confirmations_cannot_be_reflected() {
        let (a, h) = exchange(("123456", APP, HOST), ("123456", APP, HOST));
        assert!(h.check_app(&h.for_app()).is_err());
        assert!(a.check_host(&a.for_host()).is_err());
    }

    #[test]
    fn malformed_messages_are_rejected() {
        let (a, _) = AppSide::start("123456", APP, HOST);
        assert_eq!(a.finish(&[]).err(), Some(PairingError::BadMessage));
        let (h, _) = HostSide::start("123456", APP, HOST);
        assert_eq!(h.finish(&[0xff; 33]).err(), Some(PairingError::BadMessage));
    }

    #[test]
    fn codes_are_six_digits() {
        for _ in 0..100 {
            let code = new_code();
            assert_eq!(code.len(), CODE_DIGITS);
            assert_eq!(normalize_code(&format!("{} {}", &code[..3], &code[3..])), code);
        }
    }
}
