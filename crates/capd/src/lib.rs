//! `capd`, the Wixzel OS capability broker.
//!
//! Design: architecture §4.2, ADR-0007, and the v0 notes in
//! `docs/milestones/m1-capd.md`.

pub mod audit;
pub mod client;
pub mod context;
pub mod dev;
pub mod guard;
pub mod identity;
pub mod manifest;
pub mod net;
pub mod plan;
pub mod policy;
pub mod rpc;
pub mod sandbox;
pub mod schema;
pub mod server;
pub mod snapshot;
pub mod timeline;

use sha2::{Digest, Sha256};

/// The broker's version, reported to clients.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }

    #[test]
    fn sha256_matches_known_value() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
