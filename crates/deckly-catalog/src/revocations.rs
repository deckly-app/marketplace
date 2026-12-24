//! `revocations.json`: the exact releases that clients must not run. It is
//! apart from the catalog, so that a client needs neither to understand nor
//! to load listings to obey it.

use crate::check::Problems;
use crate::limits::{self, MAX_PACKAGES, MAX_REASON_CHARS, MAX_REVOCATIONS_BYTES};
use crate::{stable_version, valid_id};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The format this crate reads and writes. It is not the catalog's number.
pub const REVOCATIONS_FORMAT: u32 = 1;
/// The document, relative to the catalog's base address.
pub const REVOCATIONS_FILE: &str = "revocations.json";

/// Every revocation there ever was: none is taken back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Revocations {
    pub format: u32,
    #[serde(deserialize_with = "limits::revocations")]
    pub revocations: Vec<Revocation>,
}

/// One revoked release. Other releases of the plugin are not affected.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Revocation {
    /// The plugin ID.
    pub id: String,
    pub version: Version,
    /// The SHA-256 of every package of the release: these files are blocked.
    #[serde(deserialize_with = "limits::packages")]
    pub packages: Vec<String>,
    /// For the user, on one line.
    pub reason: String,
    pub since: String,
}

impl Default for Revocations {
    /// Nothing is revoked.
    fn default() -> Self {
        Self {
            format: REVOCATIONS_FORMAT,
            revocations: Vec::new(),
        }
    }
}

impl Revocations {
    /// Reads and checks the document. Unknown fields are ignored.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let fail = |e: String| format!("the revocations are not valid: {e:.200}");
        if bytes.len() as u64 > MAX_REVOCATIONS_BYTES {
            return Err(fail("they are too large".into()));
        }
        // First, since another format may have another shape.
        #[derive(Deserialize)]
        struct Header {
            format: u32,
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|e| fail(e.to_string()))?;
        if header.format != REVOCATIONS_FORMAT {
            return Err(fail(format!("format {} is not supported", header.format)));
        }
        let document: Self = serde_json::from_slice(bytes).map_err(|e| fail(e.to_string()))?;
        document.check().map_err(fail)?;
        Ok(document)
    }

    /// The revocation of the package file with this lowercase SHA-256. The
    /// hash decides alone: an ID and a version can be claimed by any file.
    pub fn of(&self, package_sha256: &str) -> Option<&Revocation> {
        self.revocations
            .iter()
            .find(|r| r.packages.iter().any(|p| p == package_sha256))
    }

    /// The first package that `earlier` blocks and this document does not.
    /// Within the authority of one signer that must not happen.
    pub fn missing_from<'a>(&self, earlier: &'a Self) -> Option<&'a Revocation> {
        let blocked: BTreeSet<_> = self.revocations.iter().flat_map(|r| &r.packages).collect();
        earlier
            .revocations
            .iter()
            .find(|r| r.packages.iter().any(|p| !blocked.contains(p)))
    }

    fn check(&self) -> Result<(), String> {
        let mut packages = BTreeSet::new();
        for r in &self.revocations {
            let mut p = Problems::default();
            p.check(valid_id(&r.id), || "bad plugin ID".into());
            p.check(stable_version(&r.version), || {
                "release version is not a stable version".into()
            });
            p.some("packages", r.packages.len(), MAX_PACKAGES);
            for package in &r.packages {
                p.sha256("a package", package);
            }
            p.line("the reason", &r.reason, MAX_REASON_CHARS);
            p.time("since", &r.since);
            if let Some(problem) = p.first() {
                return Err(problem.into());
            }
            if !r.packages.iter().all(|package| packages.insert(package)) {
                return Err(format!("{} {} repeats a package", r.id, r.version));
            }
        }
        Ok(())
    }
}
