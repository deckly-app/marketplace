//! What the maintainers' tool `deckly-sign` does: it makes the keys, signs
//! the offline documents and the publications, and reads a host the way
//! Deckly does. Deckly itself never links this crate.
//!
//! A build is for one environment. The normal one makes, signs and accepts
//! `production` documents only; the one with the feature `test-trust` does
//! the same for `test`, with keys that are thrown away.
//!
//! The formats are in `docs/signed-snapshots.md`, the owner's steps in
//! `docs/owner-setup.md`.

pub mod files;
pub mod host;
pub mod keys;
pub mod offline;
pub mod publication;
mod sign;

use deckly_trust::TrustRoot;

/// The clients that this build works for.
#[cfg(not(feature = "test-trust"))]
pub const ENVIRONMENT: &str = "production";
#[cfg(feature = "test-trust")]
pub const ENVIRONMENT: &str = "test";

/// The root that clients of this environment pin. For production it is the
/// one that is built into Deckly, and `first` has to be the same file. Test
/// clients pin whatever they are given, if it is a test root.
pub fn pinned(first: &[u8]) -> Result<TrustRoot, String> {
    #[cfg(not(feature = "test-trust"))]
    let root = TrustRoot::production()?;
    #[cfg(feature = "test-trust")]
    let root = TrustRoot::test(first)?;
    if root.bytes() != first {
        return Err("1.root.json is not the root that Deckly has built in".into());
    }
    Ok(root)
}
