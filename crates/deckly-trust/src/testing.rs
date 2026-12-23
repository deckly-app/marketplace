//! A disposable signer for tests: it stands in for the owner's offline root
//! and for the publishing job. Its keys are made up on the spot, stay in
//! memory and cannot be exported, so nothing it signs can outlive a test.

use crate::{CATALOG_ROLE, ENVIRONMENT, ISSUED};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::Ed25519KeyPair;
use deckly_catalog::CATALOG_FILE;
use jiff::{SignedDuration, Timestamp as Time};
use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tough::TargetName;
use tough::editor::signed::SignedRole;
use tough::key_source::KeySource;
use tough::schema::key::Key;
use tough::schema::{
    DelegatedRole, DelegatedTargets, Delegations, Hashes, KeyHolder, Metafile, PathPattern,
    PathSet, Role, RoleKeys, RoleType, Root, Snapshot, Target, Targets, Timestamp,
};
use tough::sign::Sign;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// Files by their path relative to the catalog's base address.
pub type Files = BTreeMap<String, Vec<u8>>;

/// A key that exists only in memory.
#[derive(Clone)]
pub struct TestKey(Arc<Ed25519KeyPair>);

impl TestKey {
    pub fn new() -> Result<Self> {
        Ok(Self(Arc::new(Ed25519KeyPair::generate()?)))
    }

    fn public(&self) -> Key {
        self.0.tuf_key()
    }
}

impl std::fmt::Debug for TestKey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("TestKey")
    }
}

#[tough::async_trait]
impl Sign for TestKey {
    fn tuf_key(&self) -> Key {
        self.public()
    }

    async fn sign(
        &self,
        message: &[u8],
        _: &(dyn aws_lc_rs::rand::SecureRandom + Sync),
    ) -> Result<Vec<u8>> {
        Ok(self.0.sign(message).as_ref().to_vec())
    }
}

#[tough::async_trait]
impl KeySource for TestKey {
    async fn as_sign(&self) -> Result<Box<dyn Sign>> {
        Ok(Box::new(self.clone()))
    }

    async fn write(&self, _: &str, _: &str) -> Result<()> {
        Err("a test key is never written".into())
    }
}

/// One publication of a catalog.
#[derive(Clone, Debug)]
pub struct Edition {
    /// Goes up with every new catalog.
    pub generation: u64,
    /// Goes up with every publication, also when only the dates are renewed.
    pub revision: u64,
    pub issued: SystemTime,
    pub expires: SystemTime,
    pub catalog: Vec<u8>,
}

impl Edition {
    /// Issued now and valid for a day.
    pub fn new(generation: u64, catalog: &[u8]) -> Self {
        let now = SystemTime::now();
        Self {
            generation,
            revision: generation,
            issued: now,
            expires: now + Duration::from_secs(24 * 60 * 60),
            catalog: catalog.to_vec(),
        }
    }
}

/// The offline root and the keys it trusts.
///
/// Changing a key without [`Self::issue_root`] gives what an intruder with
/// that key could sign: the root that clients trust does not know it.
#[derive(Clone, Debug)]
pub struct Authority {
    /// Offline: replaces every other key.
    pub root: TestKey,
    /// Offline: delegates the catalog to the publisher.
    pub targets: TestKey,
    /// Online: signs the catalog, and that it is current.
    pub publisher: TestKey,
    /// The paths delegated to the publisher.
    pub paths: Vec<String>,
    /// Whether the offline key also lists the catalog itself. It should not.
    pub targets_list_catalog: bool,
    /// The clients that the next root claims to be for.
    pub environment: String,
    issued: Vec<IssuedRoot>,
}

#[derive(Clone, Debug)]
struct IssuedRoot {
    root: Root,
    key: TestKey,
    bytes: Vec<u8>,
}

impl Authority {
    /// New keys, with a root for test clients.
    pub fn new() -> Result<Self> {
        Self::for_environment("test")
    }

    /// New keys, with a root that claims to be for `environment`.
    pub fn for_environment(environment: &str) -> Result<Self> {
        let mut authority = Self {
            root: TestKey::new()?,
            targets: TestKey::new()?,
            publisher: TestKey::new()?,
            paths: vec![CATALOG_FILE.into()],
            targets_list_catalog: false,
            environment: environment.into(),
            issued: Vec::new(),
        };
        authority.issue_root()?;
        Ok(authority)
    }

    /// The first root, which a client pins.
    pub fn first_root(&self) -> &[u8] {
        self.issued.first().map_or(&[], |issued| &issued.bytes)
    }

    /// Signs a root that trusts the current keys. The key of the root before
    /// signs it too, so that clients can follow.
    pub fn issue_root(&mut self) -> Result<()> {
        let root = self.describe_root(self.issued.len() as u64 + 1)?;
        let mut signed = sign(root.clone(), KeyHolder::Root(root.clone()), &self.root)?;
        if let Some(last) = self.issued.last() {
            let holder = KeyHolder::Root(last.root.clone());
            let by_last = sign(root.clone(), holder, &last.key)?;
            signed = signed.add_old_signatures(by_last.signed().signatures.clone())?;
        }
        self.issued.push(IssuedRoot {
            root,
            key: self.root.clone(),
            bytes: signed.buffer().clone(),
        });
        Ok(())
    }

    /// Everything a host serves for one edition, except details and media.
    pub fn publish(&self, edition: &Edition) -> Result<Files> {
        let expires = Time::try_from(edition.expires)?;
        let version = NonZeroU64::new(edition.revision).ok_or("revision 0")?;
        let generation = NonZeroU64::new(edition.generation).ok_or("generation 0")?;
        let offline = NonZeroU64::new(self.issued.len() as u64).ok_or("no root")?;
        // The keys as they are now, which clients may not know.
        let holder = KeyHolder::Root(self.describe_root(offline.get())?);

        let publisher = key_id(&self.publisher)?;
        let delegations = Delegations {
            keys: HashMap::from([(publisher.clone().into(), self.publisher.public())]),
            roles: vec![DelegatedRole {
                name: CATALOG_ROLE.into(),
                keyids: vec![publisher.into()],
                threshold: NonZeroU64::MIN,
                paths: PathSet::Paths(
                    self.paths
                        .iter()
                        .map(PathPattern::new)
                        .collect::<std::result::Result<_, _>>()?,
                ),
                terminating: true,
                targets: None,
            }],
        };
        let sha256 = deckly_catalog::sha256(&edition.catalog);
        let entry = Target {
            length: edition.catalog.len() as u64,
            hashes: Hashes {
                sha256: serde_json::from_value(sha256.clone().into())?,
                _extra: HashMap::new(),
            },
            custom: HashMap::from([(
                ISSUED.into(),
                Time::try_from(edition.issued)?.to_string().into(),
            )]),
            _extra: HashMap::new(),
        };
        let mut targets = Targets::new(SPEC.into(), offline, far()?);
        targets.delegations = Some(delegations.clone());
        if self.targets_list_catalog {
            targets.add_target(TargetName::new(CATALOG_FILE)?, entry.clone());
        }
        let targets = sign(targets, holder.clone(), &self.targets)?;

        let mut catalog = Targets::new(SPEC.into(), generation, expires);
        catalog.delegations = None;
        catalog.add_target(TargetName::new(CATALOG_FILE)?, entry);
        let catalog = DelegatedTargets {
            name: CATALOG_ROLE.into(),
            targets: catalog,
        };
        let catalog = sign(
            catalog,
            KeyHolder::Delegations(delegations),
            &self.publisher,
        )?;

        let mut snapshot = Snapshot::new(SPEC.into(), version, expires);
        snapshot.meta = HashMap::from([
            ("targets.json".into(), describe(&targets)),
            (format!("{CATALOG_ROLE}.json"), describe(&catalog)),
        ]);
        let snapshot = sign(snapshot, holder.clone(), &self.publisher)?;
        let mut timestamp = Timestamp::new(SPEC.into(), version, expires);
        timestamp.meta = HashMap::from([("snapshot.json".into(), describe(&snapshot))]);
        let timestamp = sign(timestamp, holder, &self.publisher)?;

        let mut files = Files::from([
            file(&targets),
            file(&catalog),
            file(&snapshot),
            file(&timestamp),
            (format!("{sha256}.{CATALOG_FILE}"), edition.catalog.clone()),
        ]);
        for (n, issued) in self.issued.iter().enumerate() {
            files.insert(format!("trust/{}.root.json", n + 1), issued.bytes.clone());
        }
        Ok(files)
    }

    fn describe_root(&self, version: u64) -> Result<Root> {
        let keys = |key: &TestKey| -> Result<RoleKeys> {
            Ok(RoleKeys {
                keyids: vec![key_id(key)?.into()],
                threshold: NonZeroU64::MIN,
                _extra: HashMap::new(),
            })
        };
        Ok(Root {
            spec_version: SPEC.into(),
            consistent_snapshot: true,
            version: NonZeroU64::new(version).ok_or("version 0")?,
            expires: far()?,
            keys: [&self.root, &self.targets, &self.publisher]
                .into_iter()
                .map(|key| Ok((key_id(key)?.into(), key.public())))
                .collect::<Result<_>>()?,
            roles: HashMap::from([
                (RoleType::Root, keys(&self.root)?),
                (RoleType::Targets, keys(&self.targets)?),
                (RoleType::Snapshot, keys(&self.publisher)?),
                (RoleType::Timestamp, keys(&self.publisher)?),
            ]),
            _extra: HashMap::from([(ENVIRONMENT.into(), self.environment.clone().into())]),
        })
    }
}

const SPEC: &str = "1.0.0";

/// The offline documents outlive every edition.
fn far() -> Result<Time> {
    Ok(Time::now().checked_add(SignedDuration::from_hours(24 * 365))?)
}

fn key_id(key: &TestKey) -> Result<Vec<u8>> {
    Ok(key.public().key_id()?.into_vec())
}

fn sign<T: Role + 'static>(role: T, holder: KeyHolder, key: &TestKey) -> Result<SignedRole<T>> {
    let keys: [Box<dyn KeySource>; 1] = [Box::new(key.clone())];
    let random = SystemRandom::new();
    let signed = SignedRole::new(role, &holder, &keys, &random);
    Ok(tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(signed)?)
}

fn describe<T: Role>(role: &SignedRole<T>) -> Metafile {
    Metafile {
        length: Some(*role.length()),
        hashes: Some(Hashes {
            sha256: role.sha256().to_vec().into(),
            _extra: HashMap::new(),
        }),
        version: role.signed().signed.version(),
        _extra: HashMap::new(),
    }
}

fn file<T: Role>(role: &SignedRole<T>) -> (String, Vec<u8>) {
    let name = role.signed().signed.filename(true);
    (format!("trust/{name}"), role.buffer().clone())
}
