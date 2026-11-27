//! `capd`, the Wixzel OS capability broker.
//!
//! Milestone 1 scope is in `docs/milestones/m1.md`. This crate is a skeleton
//! until that work starts.

/// The broker's version, reported to clients.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }
}
