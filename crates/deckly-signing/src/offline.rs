//! The owner's offline documents: all roots and targets documents, in one
//! folder. They are public; the folder is `trust` of this repository.

use crate::files::{self, MAX_DOCUMENT_BYTES};
use crate::keys::{PrivateKey, key_id};
use crate::sign::{CATALOG_ROLE, REVOCATIONS_ROLE, SPEC, encode, in_days, sign};
use crate::{ENVIRONMENT, pinned};
use deckly_catalog::{CATALOG_FILE, REVOCATIONS_FILE, sha256};
use jiff::Timestamp;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::fmt::Write;
use std::num::NonZeroU64;
use std::ops::RangeInclusive;
use std::path::Path;
use tough::schema::decoded::{Decoded, Hex};
use tough::schema::key::Key as PublicKey;
use tough::schema::{
    DelegatedRole, Delegations, KeyHolder, PathPattern, PathSet, Role, RoleKeys, RoleType, Root,
    Signed, Targets,
};
use tough::sign::Sign;

/// How long offline documents may be valid. Less than two months could end
/// before the publications do that need them.
pub const DAYS: RangeInclusive<u16> = 60..=1095;
/// When `check` begins to ask for new ones.
const RENEW_DAYS: i64 = 60;

const ENVIRONMENT_FIELD: &str = "x-deckly-environment";
const FOUR: [RoleType; 4] = [
    RoleType::Root,
    RoleType::Targets,
    RoleType::Snapshot,
    RoleType::Timestamp,
];

struct Document<T> {
    parsed: Signed<T>,
    bytes: Vec<u8>,
}

/// The folder's documents, once they were found to be a complete chain that
/// this tool could have made.
pub struct Offline {
    roots: Vec<Document<Root>>,
    first: Vec<u8>,
    newest: Root,
    targets: Document<Targets>,
}

/// `<version>.<role>.json`
pub fn versioned(name: &str) -> Option<(u64, &str)> {
    let (version, role) = name.strip_suffix(".json")?.split_once('.')?;
    let plain = !version.starts_with('0') && version.bytes().all(|b| b.is_ascii_digit());
    Some((version.parse().ok().filter(|_| plain)?, role))
}

impl Offline {
    /// Reads and checks the folder. It may have nothing but these documents.
    pub fn read(dir: &Path) -> Result<Self, String> {
        let (mut roots, mut targets) = (0, 0);
        let names = files::names(dir)?;
        if names.is_empty() {
            return Err(format!(
                "{} has no root: nothing is set up. See docs/owner-setup.md",
                dir.display()
            ));
        }
        for name in &names {
            match versioned(name) {
                Some((_, "root")) => roots += 1,
                Some((n, "targets")) => targets = targets.max(n),
                _ => {
                    return Err(format!(
                        "{} has {name:?}, which is no root or targets document",
                        dir.display()
                    ));
                }
            }
        }
        let read = |name: String| files::required(&dir.join(name), MAX_DOCUMENT_BYTES);
        let mut documents = Vec::new();
        for n in 1..=roots {
            documents.push(read(format!("{n}.root.json"))?);
        }
        Self::check(documents, targets, read(format!("{targets}.targets.json"))?)
    }

    fn check(roots: Vec<Vec<u8>>, targets_version: u64, targets: Vec<u8>) -> Result<Self, String> {
        let mut chain: Vec<Document<Root>> = Vec::new();
        for (n, bytes) in (1u64..).zip(roots) {
            let fail = |e: String| format!("{n}.root.json: {e}");
            let root: Document<Root> = parse(bytes).map_err(fail)?;
            check_root(&root.parsed.signed, n).map_err(fail)?;
            let previous = chain.last().map(|d| &d.parsed.signed);
            // A root is signed by its own key, and by the one before.
            for signer in [Some(&root.parsed.signed), previous].into_iter().flatten() {
                signer
                    .verify_role(&root.parsed)
                    .map_err(|e| fail(e.to_string()))?;
            }
            chain.push(root);
        }
        let first = chain.first().ok_or("there is no 1.root.json")?;
        let first = first.bytes.clone();
        let newest = chain.last().ok_or("there is no root")?;
        let newest = newest.parsed.signed.clone();
        let fail = |e: String| format!("{targets_version}.targets.json: {e}");
        let targets: Document<Targets> = parse(targets).map_err(fail)?;
        if targets.parsed.signed.version.get() != targets_version {
            return Err(fail("has another version".into()));
        }
        newest
            .verify_role(&targets.parsed)
            .map_err(|e| fail(e.to_string()))?;
        let offline = Self {
            roots: chain,
            first,
            newest,
            targets,
        };
        let expected = delegations(offline.signer()?)?;
        let signed = &offline.targets.parsed.signed;
        if !signed.targets.is_empty() || signed.delegations.as_ref() != Some(&expected) {
            return Err(fail(
                "does not leave exactly the catalog and the revocations to the root's signer"
                    .into(),
            ));
        }
        Ok(offline)
    }

    /// Refuses a chain that does not begin with the root that clients pin.
    pub fn check_pinned(&self) -> Result<(), String> {
        pinned(&self.first).map(drop)
    }

    pub fn first_root(&self) -> &[u8] {
        &self.first
    }

    pub fn newest_root(&self) -> &Root {
        &self.newest
    }

    /// The public key of the publishing job.
    pub fn signer(&self) -> Result<&PublicKey, String> {
        self.key_of(RoleType::Timestamp)
    }

    fn key_of(&self, role: RoleType) -> Result<&PublicKey, String> {
        let keys = self.newest.roles.get(&role);
        keys.and_then(|keys| keys.keyids.first())
            .and_then(|id| self.newest.keys.get(id))
            .ok_or_else(|| format!("the root has no {role} key"))
    }

    pub fn delegations(&self) -> Result<&Delegations, String> {
        let delegations = self.targets.parsed.signed.delegations.as_ref();
        delegations.ok_or_else(|| "the targets document delegates nothing".into())
    }

    /// Version and bytes of the newest targets document.
    pub fn targets(&self) -> (NonZeroU64, &[u8]) {
        (self.targets.parsed.signed.version, &self.targets.bytes)
    }

    /// When the first of the newest root and targets document expires.
    pub fn expires(&self) -> Timestamp {
        self.newest.expires.min(self.targets.parsed.signed.expires)
    }

    /// Every root by its name, for the signed folder of a publication.
    pub fn roots(&self) -> impl Iterator<Item = (String, &[u8])> {
        (1u64..)
            .zip(&self.roots)
            .map(|(n, root)| (format!("{n}.root.json"), root.bytes.as_slice()))
    }

    /// What the owner compares and writes down. Public facts only.
    pub fn summary(&self) -> Result<String, String> {
        let mut text = String::new();
        let days = self.expires().duration_since(Timestamp::now()).as_hours() / 24;
        let lines = [
            ("environment", ENVIRONMENT.to_string()),
            ("roots", self.roots.len().to_string()),
            ("targets document", self.targets().0.to_string()),
            ("offline key", key_id(self.key_of(RoleType::Root)?)?),
            ("signer's key", key_id(self.signer()?)?),
            ("valid until", format!("{} ({days} days)", self.expires())),
            ("SHA-256 of 1.root.json", sha256(&self.first)),
        ];
        for (name, value) in lines {
            writeln!(text, "{name}: {value}").map_err(|e| e.to_string())?;
        }
        if days < RENEW_DAYS {
            text.push_str("Sign the next root soon: docs/signer-recovery.md\n");
        }
        Ok(text)
    }
}

fn parse<T: Role + DeserializeOwned>(bytes: Vec<u8>) -> Result<Document<T>, String> {
    let parsed = serde_json::from_slice(&bytes).map_err(|e| format!("is not valid: {e:.200}"))?;
    Ok(Document { parsed, bytes })
}

/// One offline key for root and targets, another one for the snapshot and
/// the timestamp, and nothing else.
fn check_root(root: &Root, version: u64) -> Result<(), String> {
    if root.version.get() != version {
        return Err(format!("is version {}", root.version));
    }
    if !matches!(root._extra.get(ENVIRONMENT_FIELD), Some(name) if name == ENVIRONMENT) {
        return Err(format!("is not a {ENVIRONMENT} root"));
    }
    if !root.consistent_snapshot {
        return Err("does not ask for consistent snapshots".into());
    }
    let mut ids = Vec::new();
    for role in FOUR {
        let keys = root.roles.get(&role).ok_or(format!("has no {role} role"))?;
        let [id] = keys.keyids.as_slice() else {
            return Err(format!("does not name exactly one {role} key"));
        };
        if keys.threshold != NonZeroU64::MIN || !root.keys.contains_key(id) {
            return Err(format!("does not name exactly one {role} key"));
        }
        ids.push(id);
    }
    let [offline, targets, snapshot, timestamp] = ids.as_slice() else {
        return Err("has other roles".into());
    };
    if root.keys.len() != 2 || offline != targets || snapshot != timestamp || offline == snapshot {
        return Err("does not have one offline key and one signer's key".into());
    }
    Ok(())
}

fn id(key: &PublicKey) -> Result<Decoded<Hex>, String> {
    key.key_id().map_err(|e| e.to_string())
}

fn delegations(signer: &PublicKey) -> Result<Delegations, String> {
    let role = |name: &str, file: &str| {
        Ok::<_, String>(DelegatedRole {
            name: name.into(),
            keyids: vec![id(signer)?],
            threshold: NonZeroU64::MIN,
            paths: PathSet::Paths(vec![PathPattern::new(file).map_err(|e| e.to_string())?]),
            terminating: true,
            targets: None,
        })
    };
    Ok(Delegations {
        keys: HashMap::from([(id(signer)?, signer.clone())]),
        roles: vec![
            role(CATALOG_ROLE, CATALOG_FILE)?,
            role(REVOCATIONS_ROLE, REVOCATIONS_FILE)?,
        ],
    })
}

fn describe_root(
    version: NonZeroU64,
    offline: &PublicKey,
    signer: &PublicKey,
    expires: Timestamp,
) -> Result<Root, String> {
    let (offline_id, signer_id) = (id(offline)?, id(signer)?);
    let role = |id: &Decoded<Hex>| RoleKeys {
        keyids: vec![id.clone()],
        threshold: NonZeroU64::MIN,
        _extra: HashMap::new(),
    };
    Ok(Root {
        spec_version: SPEC.into(),
        consistent_snapshot: true,
        version,
        expires,
        roles: HashMap::from([
            (RoleType::Root, role(&offline_id)),
            (RoleType::Targets, role(&offline_id)),
            (RoleType::Snapshot, role(&signer_id)),
            (RoleType::Timestamp, role(&signer_id)),
        ]),
        keys: HashMap::from([(offline_id, offline.clone()), (signer_id, signer.clone())]),
        _extra: HashMap::from([(ENVIRONMENT_FIELD.into(), ENVIRONMENT.into())]),
    })
}

fn expiry(days: u16) -> Result<Timestamp, String> {
    if !DAYS.contains(&days) {
        return Err(format!(
            "offline documents are valid for {} to {} days",
            DAYS.start(),
            DAYS.end()
        ));
    }
    in_days(days)
}

fn sign_targets(
    version: NonZeroU64,
    root: &Root,
    offline: &PrivateKey,
    signer: &PublicKey,
    expires: Timestamp,
) -> Result<Vec<u8>, String> {
    let mut targets = Targets::new(SPEC.into(), version, expires);
    targets.delegations = Some(delegations(signer)?);
    let signed = sign(targets, &KeyHolder::Root(root.clone()), &[offline])?;
    encode(signed.signed())
}

/// Checks what was made together with what was there, then writes it.
fn finish(
    dir: &Path,
    mut roots: Vec<Vec<u8>>,
    root: Vec<u8>,
    targets_version: NonZeroU64,
    targets: Vec<u8>,
) -> Result<Offline, String> {
    roots.push(root.clone());
    let version = roots.len();
    let offline = Offline::check(roots, targets_version.get(), targets.clone())?;
    files::create_all(&[
        (dir.join(format!("{version}.root.json")), root),
        (dir.join(format!("{targets_version}.targets.json")), targets),
    ])?;
    Ok(offline)
}

/// Signs the root that clients will pin, and the first targets document,
/// into the folder `dir`, which has none yet.
pub fn first(
    dir: &Path,
    offline: &PrivateKey,
    signer: &PublicKey,
    days: u16,
) -> Result<Offline, String> {
    let expires = expiry(days)?;
    if !files::names(dir)?.is_empty() {
        return Err(format!(
            "{} is not empty. A first root is made once; use next-root",
            dir.display()
        ));
    }
    let root = describe_root(NonZeroU64::MIN, &offline.tuf_key(), signer, expires)?;
    let signed = sign(root.clone(), &KeyHolder::Root(root.clone()), &[offline])?;
    let targets = sign_targets(NonZeroU64::MIN, &root, offline, signer, expires)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    finish(
        dir,
        Vec::new(),
        encode(signed.signed())?,
        NonZeroU64::MIN,
        targets,
    )
}

/// Signs the next root and targets document with the offline key. It keeps
/// the keys that are not replaced. A new offline key signs too, so that both
/// old and new clients can follow.
pub fn next(
    dir: &Path,
    offline: &PrivateKey,
    new_offline: Option<&PrivateKey>,
    new_signer: Option<&PublicKey>,
    days: u16,
) -> Result<Offline, String> {
    let expires = expiry(days)?;
    let old = Offline::read(dir)?;
    if id(&offline.tuf_key())? != id(old.key_of(RoleType::Root)?)? {
        return Err(format!(
            "this is not the offline key of {}.root.json",
            old.newest.version
        ));
    }
    let new_public = new_offline.map(Sign::tuf_key);
    // What a thief signed with a replaced key must never become valid again.
    for key in [new_public.as_ref(), new_signer].into_iter().flatten() {
        let new = id(key)?;
        let used = |root: &Document<Root>| root.parsed.signed.keys.contains_key(&new);
        if old.roots.iter().any(used) {
            return Err(format!(
                "the key {} was already used in a root; make a new one",
                key_id(key)?
            ));
        }
    }
    let signer = match new_signer {
        Some(signer) => signer.clone(),
        None => old.signer()?.clone(),
    };
    let current = new_offline.unwrap_or(offline);
    let after = |n: NonZeroU64| n.checked_add(1).ok_or("there are no more versions");
    let root = describe_root(
        after(old.newest.version)?,
        &current.tuf_key(),
        &signer,
        expires,
    )?;
    let by_old = sign(
        root.clone(),
        &KeyHolder::Root(old.newest.clone()),
        &[offline],
    )?;
    let signed = sign(root.clone(), &KeyHolder::Root(root.clone()), &[current])?
        .add_old_signatures(by_old.signed().signatures.clone())
        .map_err(|e| e.to_string())?;
    let version = after(old.targets().0)?;
    let targets = sign_targets(version, &root, current, &signer, expires)?;
    let roots = old.roots.into_iter().map(|root| root.bytes).collect();
    finish(dir, roots, encode(signed.signed())?, version, targets)
}
