//! Accepts signed, current Marketplace catalog snapshots.
//!
//! The contract is `docs/signed-snapshots.md`.

#[cfg(feature = "test-trust")]
pub mod testing;

mod fresh;
mod root;
mod state;
mod trust;
mod verify;

pub use fresh::{Authorization, Fresh};
pub use root::TrustRoot;

use deckly_catalog::{Catalog, Revocations};
use fresh::Started;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::TempDir;
use tough::ExpirationEnforcement::{Safe, Unsafe};
use trust::Trust;

/// The role that the offline keys allow to sign the catalog, and only that.
const CATALOG_ROLE: &str = "catalog-publisher";
/// The role that they allow to sign the revocations, and only those.
const REVOCATIONS_ROLE: &str = "revocations";
/// The field of a root that says which clients it is for.
const ENVIRONMENT: &str = "x-deckly-environment";
/// The field of the signed catalog entry with the time it was approved.
const ISSUED: &str = "issued";

/// The longest time that a snapshot may still be current when it is loaded.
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
    revocations: Revocations,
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

    /// The releases whose copies must not run, also those that are installed.
    /// They count offline and from an old snapshot too: a revocation has no
    /// end. A suspended plugin is not one of them.
    pub fn revocations(&self) -> &Revocations {
        &self.revocations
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

/// What a client knows about one trust root, kept in a folder: the newest
/// keys and versions, and apart from them the last accepted snapshot.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    pinned: TrustRoot,
    clock: fn() -> SystemTime,
}

/// The accepted snapshot as its files came. Nothing in it is trusted when it
/// is read: they are verified again, starting from the pinned root. It does
/// not need the record of trusted versions, and does not replace it.
#[derive(Serialize, Deserialize)]
struct Accepted {
    roots: Vec<String>,
    files: BTreeMap<String, String>,
}

const ACCEPTED: &str = "accepted.json";
const CATALOG: &str = "the saved catalog";

impl Store {
    pub fn new(dir: impl Into<PathBuf>, trust: TrustRoot) -> Self {
        Self {
            dir: dir.into(),
            pinned: trust,
            clock: SystemTime::now,
        }
    }

    /// Replaces the computer's clock in a test. `tough` still uses the real one.
    #[cfg(feature = "test-trust")]
    pub fn with_clock(self, clock: fn() -> SystemTime) -> Self {
        Self { clock, ..self }
    }

    /// The last accepted snapshot, for browsing. This works offline, does not
    /// look at the dates or the trust record, and needs writable temporary
    /// storage for verification.
    pub fn cached(&self) -> Result<Option<Snapshot>, String> {
        Ok(self.accepted()?.map(|(_, snapshot, _)| snapshot))
    }

    /// The last accepted snapshot, with the root it was accepted under and
    /// its files.
    fn accepted(&self) -> Result<Option<(TrustRoot, Snapshot, verify::Files)>, String> {
        let Some(accepted) = state::read::<Accepted>(&self.dir, ACCEPTED, CATALOG)? else {
            return Ok(None);
        };
        let known = folder()?;
        let fetch = |path: &str| {
            let text = accepted.files.get(path);
            Ok(text.map(|text| text.clone().into_bytes()))
        };
        self.pinned
            .follow_all(&accepted.roots)
            .and_then(|root| {
                let (snapshot, files) = verify::verify(&root, known.path(), Unsafe, fetch)?;
                Ok(Some((root, snapshot, files)))
            })
            .map_err(|e| format!("{CATALOG} is not valid: {e}"))
    }

    /// Loads and checks the current snapshot, then replaces the accepted one.
    /// After an error the accepted one is still there. What was learned about
    /// keys and versions before the error is kept.
    ///
    /// `fetch` opens a file by its relative path. `Ok(None)` means that the
    /// host says it does not exist. No more is read than a file may have.
    pub fn refresh<F, R>(&self, mut fetch: F) -> Result<Fresh, String>
    where
        F: FnMut(&str) -> Result<Option<R>, String>,
        R: Read,
    {
        let mut load = |path: &str| {
            let file = fetch(path)?;
            file.map(|file| verify::read_limited(path, file))
                .transpose()
        };
        let _lock = state::lock(&self.dir)?;
        let mut trust = self.trust()?;
        let started = Started::new(self.clock);
        if seconds(started.time)? < trust.checked() {
            return Err(CLOCK_BEHIND.into());
        }

        // Saved one by one: whatever happens next, an old key stays replaced.
        loop {
            let path = verify::next_root(trust.root());
            let fail = |e| format!("{path}: {e}");
            let Some(root) = load(&path).map_err(fail)? else {
                break;
            };
            trust.follow(root).map_err(fail)?;
            trust.write(&self.dir)?;
        }

        let saved = self.accepted().ok().flatten();
        let known = folder()?;
        trust.prepare(known.path())?;
        let before = trust.position();
        let verified = verify::verify(trust.root(), known.path(), Safe, |path| {
            // The catalog and the revocations have their hash as a name, so
            // unchanged ones are not loaded.
            let same = saved.as_ref().and_then(|(_, _, files)| files.get(path));
            match same.filter(|_| !path.starts_with(verify::TRUST)) {
                Some(bytes) => Ok(Some(bytes.clone())),
                None => load(path),
            }
        });
        // What was verified before a failure counts, as in TUF.
        let advanced = trust.advance(known.path());
        let now = started.now();
        let accepted = verified.and_then(|(snapshot, files)| {
            advanced?;
            check_dates(&snapshot, now)?;
            // Only the offline root can end what a signer revoked, by
            // replacing that signer.
            if let Some((root, saved, _)) = &saved
                && root.same_signers(trust.root())
                && let Some(gone) = snapshot.revocations.missing_from(&saved.revocations)
            {
                return Err(format!(
                    "the revocation of {} {} is missing",
                    gone.id, gone.version
                ));
            }
            Ok((snapshot, files))
        });
        if accepted.is_ok() {
            trust.set_checked(seconds(now)?);
        }
        if accepted.is_ok() || trust.position() != before {
            trust.write(&self.dir)?;
        }
        let (snapshot, files) = accepted?;

        let files = files
            .into_iter()
            .map(|(path, bytes)| Ok((path, String::from_utf8(bytes)?)))
            .collect::<Result<_, std::string::FromUtf8Error>>()
            .map_err(|e| format!("{CATALOG} cannot be saved: {e}"))?;
        let accepted = Accepted {
            roots: trust.roots().to_vec(),
            files,
        };
        let bytes = state::encode(CATALOG, &accepted)?;
        state::write(&self.dir, ACCEPTED, CATALOG, &bytes)?;
        // It is in place, so failing now would be wrong. At worst a power
        // failure brings back the one before, which can be browsed as well.
        let _ = state::sync(&self.dir, ACCEPTED);
        Ok(Fresh::new(
            snapshot,
            started,
            self.clone(),
            trust.position(),
        ))
    }

    /// The newest keys and versions. Only a folder without any state is new:
    /// this record is always written before a catalog.
    pub(crate) fn trust(&self) -> Result<Trust, String> {
        match Trust::read(&self.dir, &self.pinned)? {
            Some(trust) => Ok(trust),
            None if !matches!(self.dir.join(ACCEPTED).try_exists(), Ok(false)) => {
                Err("the record of trusted versions is missing".into())
            }
            None => Ok(Trust::new(&self.pinned)),
        }
    }
}

fn check_dates(snapshot: &Snapshot, now: SystemTime) -> Result<(), String> {
    if snapshot.issued > now + MAX_CLOCK_ERROR {
        return Err(CLOCK_BEHIND.into());
    }
    if snapshot.expires <= now {
        return Err("the catalog has expired".into());
    }
    if snapshot.issued >= snapshot.expires {
        return Err("the catalog was issued after it expires".into());
    }
    if snapshot.expires > now + MAX_FRESHNESS {
        let days = MAX_FRESHNESS.as_secs() / (24 * 60 * 60);
        return Err(format!("the catalog is dated more than {days} days ahead"));
    }
    Ok(())
}

fn seconds(time: SystemTime) -> Result<u64, String> {
    let time = time.duration_since(UNIX_EPOCH);
    Ok(time.map_err(|_| CLOCK_BEHIND)?.as_secs())
}

/// A private folder for what `tough` writes while it works.
fn folder() -> Result<TempDir, String> {
    TempDir::new().map_err(|e| format!("no temporary folder: {e}"))
}
