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

/// Keep each document exactly as `tough` saved it. Nesting its JSON in the
/// record could put an otherwise readable document over the recursion limit.
#[derive(Serialize)]
#[serde(transparent)]
struct Document<T> {
    text: String,
    #[serde(skip)]
    parsed: Signed<T>,
}

impl<T: DeserializeOwned> Document<T> {
    fn parse(text: String) -> Result<Self, serde_json::Error> {
        let parsed = serde_json::from_str(&text)?;
        Ok(Self { text, parsed })
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Document<T> {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        // Older records embedded the object. Take its source text without
        // nesting the document parser inside the record parser. Both formats
        // go through the same depth limit and signature checks.
        let raw = <&serde_json::value::RawValue>::deserialize(reader)?.get();
        let text = if raw.starts_with('{') {
            raw.to_owned()
        } else {
            serde_json::from_str(raw).map_err(serde::de::Error::custom)?
        };
        Self::parse(text).map_err(serde::de::Error::custom)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    /// When a snapshot was last accepted, in seconds since 1970.
    checked: u64,
    /// The roots after the pinned one.
    roots: Vec<String>,
    timestamp: Option<Document<Timestamp>>,
    /// Has the versions and hashes of all the documents below it.
    snapshot: Option<Document<Snapshot>>,
}

impl Record {
    fn verify(&self, root: &TrustRoot) -> Result<(), String> {
        if let Some(timestamp) = &self.timestamp {
            root.verify(&timestamp.parsed)?;
        }
        if let Some(snapshot) = &self.snapshot {
            root.verify(&snapshot.parsed)?;
        }
        Ok(())
    }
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
        record.verify(&root).map_err(fail)?;
        Ok(Some(Self { root, record }))
    }

    /// Returns only when the record would last through a power failure, as
    /// far as the system can tell.
    pub fn write(&self, dir: &Path) -> Result<(), String> {
        let bytes = state::encode(WHAT, &self.record)?;
        let saved: Record = state::decode(WHAT, &bytes)?;
        // This exact chain has already been followed from the pinned root.
        if saved.roots != self.record.roots {
            return Err(format!("{WHAT} cannot be saved: the roots changed"));
        }
        saved
            .verify(&self.root)
            .map_err(|e| format!("{WHAT} is not valid: {e}"))?;
        state::write(dir, FILE, WHAT, &bytes)?;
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
            timestamp: record.timestamp.as_ref().map(|t| t.parsed.signed.version),
            snapshot: record.snapshot.as_ref().map(|s| s.parsed.signed.version),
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
        if !self.root.same_signers(&next) {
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
            for (name, new) in &new.parsed.signed.meta {
                let old = old.parsed.signed.meta.get(name);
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
    old: Option<&Document<T>>,
    new: Option<&Document<T>>,
) -> Result<(), String> {
    match (old.map(|d| &d.parsed), new.map(|d| &d.parsed)) {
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

fn put<T>(known: &Path, name: &str, document: Option<&Document<T>>) -> Result<(), String> {
    let Some(document) = document else {
        return Ok(());
    };
    fs::write(known.join(name), &document.text).map_err(|e| format!("{name}: {e}"))
}

fn get<T: DeserializeOwned>(known: &Path, name: &str) -> Result<Option<Document<T>>, String> {
    let fail = |e: String| format!("{name}: {e}");
    match fs::read_to_string(known.join(name)) {
        Ok(text) => Document::parse(text)
            .map(Some)
            .map_err(|e| fail(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(fail(e.to_string())),
    }
}
