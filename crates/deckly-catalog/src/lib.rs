//! The Marketplace catalog format v1: what the registry publishes and Deckly
//! reads. Parsing, local search and release selection; no I/O.
//!
//! The contract is `docs/catalog-v1.md`.

mod check;
mod client;
pub mod limits;
mod revocations;
mod select;

pub use check::{stable_version, valid_id, valid_time};
pub use client::Client;
pub use revocations::{REVOCATIONS_FILE, REVOCATIONS_FORMAT, Revocation, Revocations};
pub use select::{Host, Offer};

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The catalog format this crate reads and writes.
pub const FORMAT: u32 = 1;
/// The index file, relative to the catalog's base address.
pub const CATALOG_FILE: &str = "catalog.json";

/// The index: everything needed to search and to pick a release.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub format: u32,
    #[serde(deserialize_with = "limits::listings")]
    pub listings: Vec<Listing>,
    /// Not shown and not for new installs. Copies that a user has may still
    /// be updated. These and the suspended ones are not in `listings`, so a
    /// client that does not know about them offers neither.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "limits::listings")]
    pub unlisted: Vec<Withheld>,
    /// Shown with the reason, but neither installed nor updated. Copies that
    /// a user has go on working.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "limits::listings")]
    pub suspended: Vec<Withheld>,
}

/// A listing that is not on offer, and why.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Withheld {
    /// When it was decided: `YYYY-MM-DDTHH:MM:SSZ`.
    pub since: String,
    /// For the user, on one line.
    pub reason: String,
    pub listing: Listing,
}

/// The maintainers advise against a plugin, which can still be installed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Deprecated {
    pub since: String,
    pub reason: String,
    /// The ID of a plugin to use instead. It may be missing in the catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
}

/// One plugin with its approved releases.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub id: String,
    pub publisher: Publisher,
    pub badge: Badge,
    pub repository: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<Deprecated>,
    #[serde(deserialize_with = "limits::releases")]
    pub releases: Vec<Release>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Publisher {
    /// Stays the same when the display name changes.
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Badge {
    Deckly,
    Community,
}

/// One approved release. The texts belong to the release, so an older
/// release is searched and shown as it was approved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    pub name: String,
    pub summary: String,
    pub license: String,
    #[serde(deserialize_with = "limits::categories")]
    pub categories: Vec<String>,
    #[serde(deserialize_with = "limits::tags")]
    pub tags: Vec<String>,
    #[serde(deserialize_with = "limits::actions")]
    pub actions: Vec<Action>,
    pub deckly: DecklyRange,
    /// The plugin protocol number the release needs.
    pub protocol: u32,
    pub source: Source,
    #[serde(deserialize_with = "limits::packages")]
    pub packages: Vec<Package>,
    pub icon: Image,
    pub details: Asset,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub name: String,
}

/// The Deckly versions a release works with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecklyRange {
    pub min: Version,
    /// The first version it no longer works with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<Version>,
}

/// The reviewed source of a release.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub repository: String,
    /// The full commit hash.
    pub revision: String,
}

/// One installable archive, identified by its size and SHA-256.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(deserialize_with = "limits::targets")]
    pub targets: Vec<Target>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    /// A target triple, as in the plugin manifest's `programs`.
    pub target: String,
    /// The desktop sessions it works in. Linux only, and required there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "limits::sessions")]
    pub sessions: Vec<Session>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Session {
    X11,
    Wayland,
}

/// A file next to the index, named after its content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub sha256: String,
    pub bytes: u64,
}

/// A PNG image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub sha256: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
}

/// The rest of one release, loaded when it is shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Details {
    pub id: String,
    pub version: Version,
    pub description: String,
    pub changelog: String,
    #[serde(deserialize_with = "limits::access")]
    pub access: Vec<Access>,
    #[serde(deserialize_with = "limits::paid_services")]
    pub paid_services: Vec<String>,
    pub support_url: String,
    #[serde(deserialize_with = "limits::screenshots")]
    pub screenshots: Vec<Image>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<Image>,
}

/// Declared access: what the plugin accesses and why.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Access {
    pub what: String,
    pub why: String,
}

impl Asset {
    /// Where the details document is, relative to the catalog's base address.
    pub fn details_path(&self) -> String {
        format!("details/{}.json", self.sha256)
    }
}

impl Image {
    /// Where the image is, relative to the catalog's base address.
    pub fn path(&self) -> String {
        format!("media/{}.png", self.sha256)
    }
}

/// The lowercase SHA-256 of `bytes`.
pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Catalog {
    /// Every listing, also those that are not on offer.
    pub fn all(&self) -> impl Iterator<Item = &Listing> {
        let withheld = self.unlisted.iter().chain(&self.suspended);
        self.listings.iter().chain(withheld.map(|w| &w.listing))
    }

    /// Reads and checks an index. Unknown fields are ignored.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let fail = |e: String| format!("the catalog is not valid: {e:.200}");
        if bytes.len() as u64 > limits::MAX_CATALOG_BYTES {
            return Err(fail("it is too large".into()));
        }
        // First, since another format may have another shape.
        #[derive(Deserialize)]
        struct Header {
            format: u32,
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|e| fail(e.to_string()))?;
        if header.format != FORMAT {
            return Err(fail(format!("format {} is not supported", header.format)));
        }
        let catalog: Self = serde_json::from_slice(bytes).map_err(|e| fail(e.to_string()))?;
        catalog.check().map_err(fail)?;
        Ok(catalog)
    }
}
