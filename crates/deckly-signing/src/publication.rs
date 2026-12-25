//! Signing a publication of a generated catalog, in the publishing job.
//!
//! The numbers come from the site folder, which has the files of every
//! earlier publication, also of one that never reached the host. No number is
//! used twice. `deckly-registry publish` checks the result against the
//! same folder.

use crate::files::{self, MAX_DOCUMENT_BYTES};
use crate::keys::{PrivateKey, key_id};
use crate::offline::{Offline, versioned};
use crate::sign::{CATALOG_ROLE, REVOCATIONS_ROLE, SPEC, describe, encode, hash, in_days, sign};
use deckly_catalog::limits::{MAX_CATALOG_BYTES, MAX_REVOCATIONS_BYTES};
use deckly_catalog::{CATALOG_FILE, Catalog, REVOCATIONS_FILE, Revocations, sha256};
use jiff::Timestamp as Time;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::fs;
use std::num::NonZeroU64;
use std::ops::RangeInclusive;
use std::path::Path;
use tough::TargetName;
use tough::schema::{
    DelegatedTargets, KeyHolder, Metafile, Role, Signed, Snapshot, Target, Targets, Timestamp,
};
use tough::sign::Sign;

/// How long a publication may be current. Clients refuse more than 30 days
/// from their own clock, which may be a little behind.
pub const DAYS: RangeInclusive<u16> = 1..=29;

const TIMESTAMP: &str = "timestamp.json";
const ISSUED: &str = "issued";

/// The two files that are signed, each by its own role.
const SIGNED: [(&str, &str, u64); 2] = [
    (CATALOG_ROLE, CATALOG_FILE, MAX_CATALOG_BYTES),
    (REVOCATIONS_ROLE, REVOCATIONS_FILE, MAX_REVOCATIONS_BYTES),
];

/// What the site folder says is current.
struct Current {
    timestamp: Signed<Timestamp>,
    /// The documents of the two roles, in the order of [`SIGNED`].
    roles: Vec<(NonZeroU64, Vec<u8>, Signed<Targets>)>,
}

fn parse<T: DeserializeOwned>(name: &str, bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("{name} is not valid: {e:.200}"))
}

/// The document that `list` names for `role`, with the hash that it says.
fn listed(
    trust: &Path,
    list: &HashMap<String, Metafile>,
    role: &str,
) -> Result<(NonZeroU64, Vec<u8>), String> {
    let meta = list
        .get(&format!("{role}.json"))
        .ok_or_else(|| format!("the site does not list {role}.json"))?;
    let name = format!("{}.{role}.json", meta.version);
    let bytes = files::required(&trust.join(&name), MAX_DOCUMENT_BYTES)?;
    if meta.hashes != Some(hash(&bytes)?) {
        return Err(format!("trust/{name} on the site is not the listed one"));
    }
    Ok((meta.version, bytes))
}

impl Current {
    /// `None` when nothing was ever published to `site`.
    fn read(site: &Path) -> Result<Option<Self>, String> {
        let trust = site.join("trust");
        let Some(bytes) = files::read(&trust.join(TIMESTAMP), MAX_DOCUMENT_BYTES)? else {
            if !files::names(site)?.is_empty() {
                return Err(format!(
                    "{} has files, but no trust/{TIMESTAMP}. Restore it: it is the record of used versions",
                    site.display()
                ));
            }
            return Ok(None);
        };
        let timestamp: Signed<Timestamp> = parse(TIMESTAMP, &bytes)?;
        let (_, bytes) = listed(&trust, &timestamp.signed.meta, "snapshot")?;
        let snapshot: Signed<Snapshot> = parse("the snapshot", &bytes)?;
        let mut roles = Vec::new();
        for (role, _, _) in SIGNED {
            let (version, bytes) = listed(&trust, &snapshot.signed.meta, role)?;
            let document = parse(role, &bytes)?;
            roles.push((version, bytes, document));
        }
        Ok(Some(Self { timestamp, roles }))
    }
}

/// Copies the catalog and the revocations that `site` serves into the new
/// folder `out`, under the names that `generate --previous` needs. Only
/// their hashes are checked.
pub fn current(site: &Path, out: &Path) -> Result<(), String> {
    let current = Current::read(site)?
        .ok_or_else(|| format!("{}: nothing is published there", site.display()))?;
    let mut found = Vec::new();
    for ((role, file, max), (_, _, document)) in SIGNED.into_iter().zip(&current.roles) {
        let name = TargetName::new(file).map_err(|e| e.to_string())?;
        let entry = document.signed.targets.get(&name);
        let entry = entry.ok_or_else(|| format!("{role} does not list {file}"))?;
        let hex: String = entry
            .hashes
            .sha256
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let path = site.join(format!("{hex}.{file}"));
        let bytes = files::required(&path, max)?;
        if sha256(&bytes) != hex {
            return Err(format!("{} does not match its name", path.display()));
        }
        found.push((out.join(file), bytes));
    }
    create(out, &found)
}

/// Writes `files` into the new folder `out`, or leaves nothing.
fn create(out: &Path, files: &[(std::path::PathBuf, Vec<u8>)]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", out.display());
    // Fails when it exists, so only our own folder is ever removed.
    fs::create_dir(out).map_err(fail)?;
    let mut folders = files.iter().filter_map(|(path, _)| path.parent());
    let result = folders
        .try_for_each(|dir| fs::create_dir_all(dir).map_err(fail))
        .and_then(|()| files::create_all(files));
    if result.is_err() {
        let _ = fs::remove_dir_all(out);
    }
    result
}

/// The highest version of any document of the publishing job in the site.
fn highest(site: &Path, current: Option<&Current>) -> Result<u64, String> {
    let trust = site.join("trust");
    let names = files::names(&trust)?;
    let used = names
        .iter()
        .filter_map(|name| versioned(name))
        .filter(|(_, role)| !matches!(*role, "root" | "targets"))
        .map(|(version, _)| version);
    let timestamp = current.map(|c| c.timestamp.signed.version.get());
    Ok(used.chain(timestamp).max().unwrap_or(0))
}

/// What was signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub generation: NonZeroU64,
    /// Of the snapshot and the timestamp.
    pub version: NonZeroU64,
    pub expires: Time,
}

/// Signs the output of `deckly-registry generate` in `generated` into the new
/// folder `out`, laid out as `deckly-registry publish` needs it. An unchanged
/// catalog keeps its generation and gets new dates only. `first` says that
/// nothing was ever published; it has to be right, so that a wrong path never
/// starts the numbers again.
pub fn sign_publication(
    generated: &Path,
    offline: &Offline,
    site: &Path,
    out: &Path,
    key: &PrivateKey,
    days: u16,
    first: bool,
) -> Result<Summary, String> {
    offline.check_pinned()?;
    let public = key.tuf_key();
    let delegations = offline.delegations()?;
    if public != *offline.signer()? {
        return Err(format!(
            "this key is {}, but the newest root names the signer {}",
            key_id(&public)?,
            key_id(offline.signer()?)?
        ));
    }
    if !DAYS.contains(&days) {
        return Err(format!(
            "a publication is current for {} to {} days",
            DAYS.start(),
            DAYS.end()
        ));
    }
    let expires = in_days(days)?;
    if offline.expires() <= expires {
        return Err(format!(
            "the root or targets document expires at {}, before the publication would. \
             Sign the next root first: docs/signer-recovery.md",
            offline.expires()
        ));
    }

    let current = Current::read(site)?;
    match (&current, first) {
        (None, false) => {
            return Err(format!(
                "nothing is published in {}. Only the very first publication may say --first",
                site.display()
            ));
        }
        (Some(_), true) => return Err("this is not the first publication".into()),
        _ => {}
    }
    let mut contents = Vec::new();
    for (_, file, max) in SIGNED {
        contents.push(files::required(&generated.join(file), max)?);
    }
    if let [catalog, revocations] = contents.as_slice() {
        Catalog::parse(catalog)?;
        Revocations::parse(revocations)?;
    }

    let next = highest(site, current.as_ref())?.checked_add(1);
    let version = next
        .and_then(NonZeroU64::new)
        .ok_or("there are no more versions")?;
    // Both or none: they are one generation.
    let unchanged = current.as_ref().filter(|current| {
        current.roles.iter().zip(SIGNED).zip(&contents).all(
            |(((_, _, document), (role, file, _)), content)| {
                delegations.verify_role(document, role).is_ok()
                    && document.signed.expires > expires
                    && lists(&document.signed, file, content)
            },
        )
    });
    let mut roles = Vec::new();
    match unchanged {
        Some(current) => {
            for (version, bytes, _) in &current.roles {
                roles.push((*version, bytes.clone()));
            }
        }
        None => {
            let issued = Time::from_second(Time::now().as_second()).map_err(|e| e.to_string())?;
            for ((role, file, _), content) in SIGNED.into_iter().zip(&contents) {
                let mut targets = Targets::new(SPEC.into(), version, offline.expires());
                targets.delegations = None;
                let entry = Target {
                    length: content.len() as u64,
                    hashes: hash(content)?,
                    custom: HashMap::from([(ISSUED.into(), issued.to_string().into())]),
                    _extra: HashMap::new(),
                };
                targets.add_target(TargetName::new(file).map_err(|e| e.to_string())?, entry);
                let document = DelegatedTargets {
                    name: role.into(),
                    targets,
                };
                let holder = KeyHolder::Delegations(delegations.clone());
                let signed = sign(document, &holder, &[key])?;
                roles.push((version, encode(signed.signed())?));
            }
        }
    }

    let holder = KeyHolder::Root(offline.newest_root().clone());
    let (targets_version, targets) = offline.targets();
    let mut snapshot = Snapshot::new(SPEC.into(), version, expires);
    snapshot.meta = HashMap::from([("targets.json".into(), describe(targets_version, targets)?)]);
    let trust = out.join("trust");
    let mut files = vec![(
        trust.join(format!("{targets_version}.targets.json")),
        targets.to_vec(),
    )];
    for ((role, file, _), ((n, bytes), content)) in
        SIGNED.into_iter().zip(roles.iter().zip(&contents))
    {
        snapshot
            .meta
            .insert(format!("{role}.json"), describe(*n, bytes)?);
        files.push((trust.join(format!("{n}.{role}.json")), bytes.clone()));
        files.push((
            out.join(format!("{}.{file}", sha256(content))),
            content.clone(),
        ));
    }
    let snapshot = encode(sign(snapshot, &holder, &[key])?.signed())?;
    let mut timestamp = Timestamp::new(SPEC.into(), version, expires);
    timestamp.meta = HashMap::from([("snapshot.json".into(), describe(version, &snapshot)?)]);
    let timestamp = encode(sign(timestamp, &holder, &[key])?.signed())?;
    files.push((trust.join(format!("{version}.snapshot.json")), snapshot));
    files.push((trust.join(TIMESTAMP), timestamp));
    for (name, bytes) in offline.roots() {
        files.push((trust.join(name), bytes.to_vec()));
    }
    create(out, &files)?;
    let (generation, _) = roles.first().ok_or("no catalog was signed")?;
    Ok(Summary {
        generation: *generation,
        version,
        expires,
    })
}

fn lists(targets: &Targets, file: &str, content: &[u8]) -> bool {
    let (Ok(name), Ok(hashes)) = (TargetName::new(file), hash(content)) else {
        return false;
    };
    targets.targets.get(&name).is_some_and(|entry| {
        entry.hashes.sha256 == hashes.sha256 && entry.length == content.len() as u64
    })
}

/// The version of a site's timestamp.
pub fn timestamp_version(bytes: &[u8]) -> Result<u64, String> {
    let timestamp: Signed<Timestamp> = parse(TIMESTAMP, bytes)?;
    Ok(timestamp.signed.version().get())
}
