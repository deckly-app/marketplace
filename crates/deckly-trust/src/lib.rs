//! Accepts signed, current Marketplace catalog snapshots.
//!
//! The contract is `docs/signed-snapshots.md`.

#[cfg(feature = "test-trust")]
pub mod testing;

mod fresh;
mod root;
mod state;
mod verify;

pub use fresh::{Authorization, Fresh};
pub use root::TrustRoot;

use deckly_catalog::{CATALOG_FILE, Catalog};
use fresh::Started;
use state::Accepted;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::TempDir;
use tough::ExpirationEnforcement::{Safe, Unsafe};

/// The role that the offline keys allow to sign the catalog, and only that.
const CATALOG_ROLE: &str = "catalog-publisher";
/// The field of a root that says which clients it is for.
const ENVIRONMENT: &str = "x-deckly-environment";
/// The field of the signed catalog entry with the time it was approved.
const ISSUED: &str = "issued";

/// The longest time that a snapshot may claim to be current.
const MAX_FRESHNESS: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How far a computer's clock may be behind the publisher's.
const MAX_CLOCK_ERROR: Duration = Duration::from_secs(10 * 60);
const CLOCK_BEHIND: &str =
    "this computer's clock seems to be behind, so nothing can be called current";

/// An authentic catalog, for browsing. It may be old: only [`Fresh`] can
/// authorize an install.
///
/// ```compile_fail,E0599
/// fn install(cached: deckly_trust::Snapshot, offer: deckly_catalog::Offer) {
///     cached.authorize(&offer);
/// }
/// ```
#[derive(Clone, Debug)]
pub struct Snapshot {
    catalog: Catalog,
    bytes: Vec<u8>,
    generation: u64,
    issued: SystemTime,
    expires: SystemTime,
}

impl Snapshot {
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The signed `catalog.json`, unchanged.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Goes up with every new catalog.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// When the publisher signed this catalog, to show with its listings.
    pub fn issued(&self) -> SystemTime {
        self.issued
    }
}

/// The accepted snapshot of one trust root, kept in a folder.
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    trust: TrustRoot,
    clock: fn() -> SystemTime,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>, trust: TrustRoot) -> Self {
        Self {
            dir: dir.into(),
            trust,
            clock: SystemTime::now,
        }
    }

    /// Replaces the computer's clock in a test. `tough` still uses the real one.
    #[cfg(feature = "test-trust")]
    pub fn with_clock(self, clock: fn() -> SystemTime) -> Self {
        Self { clock, ..self }
    }

    /// The last accepted snapshot, for browsing. This works offline and does
    /// not look at the dates.
    pub fn cached(&self) -> Result<Option<Snapshot>, String> {
        let Some(accepted) = state::read(&self.dir)? else {
            return Ok(None);
        };
        let known = folder()?;
        Ok(Some(self.replay(&accepted.files, known.path())?.snapshot))
    }

    /// Loads and checks the current snapshot, then replaces the accepted one.
    /// After an error the accepted one is still there.
    pub fn refresh<F>(&self, mut fetch: F) -> Result<Fresh, String>
    where
        F: FnMut(&str, u64) -> Result<Option<Vec<u8>>, String>,
    {
        let _lock = state::lock(&self.dir)?;
        let accepted = state::read(&self.dir)?;
        // The replay leaves in `known` what the next snapshot has to follow.
        let known = folder()?;
        let before = accepted
            .as_ref()
            .map(|accepted| self.replay(&accepted.files, known.path()))
            .transpose()?;
        let started = Started::now(self.clock);
        let now = started.time;
        let checked = now
            .duration_since(UNIX_EPOCH)
            .map_err(|_| CLOCK_BEHIND)?
            .as_secs();
        if accepted.as_ref().is_some_and(|a| checked < a.checked) {
            return Err(CLOCK_BEHIND.into());
        }

        let root = before.as_ref().map_or(&self.trust, |b| &b.root);
        let saved = |path: &str| {
            // Its name is its hash, unlike that of the documents.
            let catalog = path.strip_suffix(CATALOG_FILE)?;
            let files = &accepted.as_ref()?.files;
            files.get(path).filter(|_| !catalog.contains('/')).cloned()
        };
        let verified = verify::verify(root, known.path(), Safe, |path, max| match saved(path) {
            Some(bytes) => Ok(Some(bytes)),
            None => fetch(path, max),
        })?;
        let snapshot = &verified.snapshot;
        if snapshot.issued > now + MAX_CLOCK_ERROR {
            return Err(CLOCK_BEHIND.into());
        }
        if snapshot.expires <= now {
            return Err("the catalog has expired".into());
        }
        if snapshot.expires > now + MAX_FRESHNESS {
            let days = MAX_FRESHNESS.as_secs() / (24 * 60 * 60);
            return Err(format!("the catalog is dated more than {days} days ahead"));
        }
        // `tough` has refused lower generations, unless the signer is new.
        if let Some(before) = before.filter(|_| !verified.signer_replaced) {
            let old = &before.snapshot;
            if old.generation == snapshot.generation && old.bytes != snapshot.bytes {
                return Err(format!(
                    "the catalog of generation {} was replaced",
                    old.generation
                ));
            }
        }

        // The next replay needs every root since the pinned one.
        let mut files = accepted.map(|a| a.files).unwrap_or_default();
        files.retain(|path, _| path.ends_with(verify::ROOT));
        files.extend(verified.files);
        state::write(&self.dir, Accepted { checked, files })?;
        Ok(Fresh::new(verified.snapshot, started))
    }

    /// Verifies saved files again, starting from the pinned root.
    fn replay(&self, files: &verify::Files, known: &Path) -> Result<verify::Verified, String> {
        verify::verify(&self.trust, known, Unsafe, |path, _| {
            Ok(files.get(path).cloned())
        })
        .map_err(|e| format!("the saved catalog is not valid: {e}"))
    }
}

/// A private folder for what `tough` writes while it works.
fn folder() -> Result<TempDir, String> {
    TempDir::new().map_err(|e| format!("no temporary folder: {e}"))
}
