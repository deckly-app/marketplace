//! What a client knows about its publisher: the newest root, and the newest
//! documents that say what is current. It is kept apart from the catalog,
//! because it has to outlast one that did not arrive or got lost.

use crate::TrustRoot;
use crate::state;
use crate::verify::{MAX_ROOTS, TRUST};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::num::NonZeroU64;
use std::path::Path;
use tough::schema::{Role, Signed, Snapshot, Timestamp};

const FILE: &str = "trust.json";
const WHAT: &str = "the record of trusted versions";

/// Where `tough` keeps the last documents that it verified. It compares new
/// ones with these.
const KNOWN_TIMESTAMP: &str = "timestamp.json";
const KNOWN_SNAPSHOT: &str = "snapshot.json";

#[derive(Default, Serialize, Deserialize)]
struct Record {
    /// When a snapshot was last accepted, in seconds since 1970.
    checked: u64,
    /// The roots after the pinned one.
    roots: Vec<String>,
    timestamp: Option<Signed<Timestamp>>,
    /// Has the versions and hashes of all the documents below it.
    snapshot: Option<Signed<Snapshot>>,
}

/// The versions that a client has seen. They change with every publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    root: NonZeroU64,
    timestamp: Option<NonZeroU64>,
    snapshot: Option<NonZeroU64>,
}

pub struct Trust {
    root: TrustRoot,
    record: Record,
}

impl Trust {
    /// Before the first refresh.
    pub fn new(pinned: &TrustRoot) -> Self {
        Self {
            root: pinned.clone(),
            record: Record::default(),
        }
    }

    /// Reads the record and verifies it, starting from the pinned root.
    pub fn read(dir: &Path, pinned: &TrustRoot) -> Result<Option<Self>, String> {
        let Some(record) = state::read::<Record>(dir, FILE, WHAT)? else {
            return Ok(None);
        };
        let fail = |e: String| format!("{WHAT} is not valid: {e}");
        let root = pinned.follow_all(&record.roots).map_err(fail)?;
        if let Some(timestamp) = &record.timestamp {
            root.verify(timestamp).map_err(fail)?;
        }
        if let Some(snapshot) = &record.snapshot {
            root.verify(snapshot).map_err(fail)?;
        }
        Ok(Some(Self { root, record }))
    }

    /// Returns only when the record would last through a power failure, as
    /// far as the system can tell.
    pub fn write(&self, dir: &Path) -> Result<(), String> {
        state::write(dir, FILE, WHAT, &self.record)?;
        state::sync(dir, FILE).map_err(|e| format!("{WHAT} cannot be saved: {e}"))
    }

    pub fn root(&self) -> &TrustRoot {
        &self.root
    }

    pub fn roots(&self) -> &[String] {
        &self.record.roots
    }

    pub fn checked(&self) -> u64 {
        self.record.checked
    }

    pub fn set_checked(&mut self, seconds: u64) {
        self.record.checked = seconds;
    }

    pub fn position(&self) -> Position {
        let record = &self.record;
        Position {
            root: self.root.version(),
            timestamp: record.timestamp.as_ref().map(|t| t.signed.version),
            snapshot: record.snapshot.as_ref().map(|s| s.signed.version),
        }
    }

    /// Goes on to the next root.
    pub fn follow(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        if self.record.roots.len() >= MAX_ROOTS {
            return Err(format!("more than {MAX_ROOTS} roots follow the pinned one"));
        }
        let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
        let next = self.root.follow(&text)?;
        // What a replaced signer said is current no longer counts, so that
        // the owner can recover from a thief who used up the versions.
        if next.signers() != self.root.signers() {
            self.record.timestamp = None;
            self.record.snapshot = None;
        }
        self.record.roots.push(text);
        self.root = next;
        Ok(())
    }

    /// Gives `tough` what the next documents have to follow.
    pub fn prepare(&self, known: &Path) -> Result<(), String> {
        put(known, KNOWN_TIMESTAMP, self.record.timestamp.as_ref())?;
        put(known, KNOWN_SNAPSHOT, self.record.snapshot.as_ref())
    }

    /// Takes over what `tough` has verified, even if it failed later on. An
    /// error, and no change, when a version has other content than before:
    /// `tough` itself only refuses lower versions.
    pub fn advance(&mut self, known: &Path) -> Result<(), String> {
        let timestamp = get(known, KNOWN_TIMESTAMP)?;
        let snapshot = get(known, KNOWN_SNAPSHOT)?;
        compare(self.record.timestamp.as_ref(), timestamp.as_ref())?;
        compare(self.record.snapshot.as_ref(), snapshot.as_ref())?;
        if let (Some(old), Some(new)) = (&self.record.snapshot, &snapshot) {
            for (name, new) in &new.signed.meta {
                let old = old.signed.meta.get(name);
                if let Some(old) = old.filter(|old| old.version == new.version)
                    && let (Some(old), Some(hash)) = (&old.hashes, &new.hashes)
                    && old != hash
                {
                    return Err(changed(&format!("{}.{name}", new.version)));
                }
            }
        }
        self.record.timestamp = timestamp;
        self.record.snapshot = snapshot;
        Ok(())
    }
}

fn compare<T: Role + PartialEq>(
    old: Option<&Signed<T>>,
    new: Option<&Signed<T>>,
) -> Result<(), String> {
    match (old, new) {
        (Some(old), Some(new))
            if old.signed.version() == new.signed.version() && old.signed != new.signed =>
        {
            Err(changed(&new.signed.filename(true)))
        }
        _ => Ok(()),
    }
}

fn changed(name: &str) -> String {
    format!("{TRUST}{name} was changed without a new version")
}

fn put<T: Serialize>(known: &Path, name: &str, document: Option<&T>) -> Result<(), String> {
    let Some(document) = document else {
        return Ok(());
    };
    let bytes = serde_json::to_vec(document).map_err(|e| e.to_string())?;
    fs::write(known.join(name), bytes).map_err(|e| format!("{name}: {e}"))
}

fn get<T: DeserializeOwned>(known: &Path, name: &str) -> Result<Option<T>, String> {
    let fail = |e: String| format!("{name}: {e}");
    match fs::read(known.join(name)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| fail(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(fail(e.to_string())),
    }
}
