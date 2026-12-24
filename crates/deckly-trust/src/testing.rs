//! A disposable signer for tests: it stands in for the owner's offline root
//! and for the publishing job. Its keys are made up on the spot, stay in
//! memory and cannot be exported, so nothing it signs can outlive a test.

use crate::{CATALOG_ROLE, ENVIRONMENT, ISSUED, REVOCATIONS_ROLE};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::Ed25519KeyPair;
use deckly_catalog::{CATALOG_FILE, REVOCATIONS_FILE, Revocations};
use jiff::{SignedDuration, Timestamp as Time};
use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tough::TargetName;
use tough::editor::signed::SignedRole;
use tough::key_source::KeySource;
use tough::schema::decoded::{Decoded, Hex};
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
    /// How long this publication is current. The other documents stay valid
    /// for longer, so that a renewal does not have to change them.
    pub expires: SystemTime,
    pub catalog: Vec<u8>,
    pub revocations: Vec<u8>,
}

impl Edition {
    /// Issued now and valid for a day, with nothing revoked.
    pub fn new(generation: u64, catalog: &[u8]) -> Self {
        let now = SystemTime::now();
        Self {
            generation,
            revision: generation,
            issued: now,
            expires: now + Duration::from_secs(24 * 60 * 60),
            catalog: catalog.to_vec(),
            revocations: serde_json::to_vec(&Revocations::default()).unwrap_or_default(),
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
    /// Separate online keys, when the publisher does not sign both roles.
    pub timestamp: Option<TestKey>,
    pub snapshot: Option<TestKey>,
    /// The paths delegated to the publisher.
    pub paths: Vec<String>,
    /// The paths delegated to the signer of revocations; without any, there
    /// is no such role.
    pub revocation_paths: Vec<String>,
    /// Whether the offline key also lists the catalog itself. It should not.
    pub targets_list_catalog: bool,
    /// More roles after these two, each with the files that it lists.
    pub other_roles: Vec<(String, Vec<String>)>,
    /// Issue roots that do not ask for consistent snapshots. They should.
    pub inconsistent: bool,
    /// Leaves out what binds the documents to each other. It should not.
    pub omit_hashes: bool,
    /// Issue a root that lists the publisher's ID but omits its public key.
    pub omit_publisher_key: bool,
    /// Signs the snapshot with this version instead of the edition's
    /// revision, as a mistake could.
    pub snapshot_version: Option<u64>,
    /// An extension signed into the snapshot and timestamp.
    pub extension: Option<serde_json::Value>,
    /// The clients that the next root claims to be for.
    pub environment: String,
    /// When every document but the snapshot and timestamp expires.
    expires: Time,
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
            timestamp: None,
            snapshot: None,
            paths: vec![CATALOG_FILE.into()],
            revocation_paths: vec![REVOCATIONS_FILE.into()],
            targets_list_catalog: false,
            other_roles: Vec::new(),
            inconsistent: false,
            omit_hashes: false,
            omit_publisher_key: false,
            snapshot_version: None,
            extension: None,
            environment: environment.into(),
            expires: Time::now().checked_add(SignedDuration::from_hours(24 * 365))?,
            issued: Vec::new(),
        };
        authority.issue_root()?;
        Ok(authority)
    }

    /// The first root, which a client pins.
    pub fn first_root(&self) -> &[u8] {
        self.issued.first().map_or(&[], |issued| &issued.bytes)
    }

    /// Dates everything but the snapshot and timestamp from now on. Issue a
    /// root next, or published versions change their content.
    pub fn set_offline_expiry(&mut self, expires: SystemTime) -> Result<()> {
        self.expires = Time::try_from(expires)?;
        Ok(())
    }

    /// Signs a root that trusts the current keys. The key of the root before
    /// signs it too, so that clients can follow.
    pub fn issue_root(&mut self) -> Result<()> {
        let mut root = self.describe_root(self.issued.len() as u64 + 1)?;
        if self.omit_publisher_key {
            root.keys
                .remove(&Decoded::<Hex>::from(key_id(&self.publisher)?));
        }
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
    /// The same version of a document always has the same bytes, unless its
    /// content changed: that is what an intruder or a mistake could do.
    pub fn publish(&self, edition: &Edition) -> Result<Files> {
        let expires = Time::try_from(edition.expires)?;
        let version = NonZeroU64::new(edition.revision).ok_or("revision 0")?;
        let generation = NonZeroU64::new(edition.generation).ok_or("generation 0")?;
        let offline = NonZeroU64::new(self.issued.len() as u64).ok_or("no root")?;
        // The keys as they are now, which clients may not know.
        let holder = KeyHolder::Root(self.describe_root(offline.get())?);

        let catalog_role = (CATALOG_ROLE.to_string(), self.paths.clone());
        let revocations = (!self.revocation_paths.is_empty())
            .then(|| (REVOCATIONS_ROLE.to_string(), self.revocation_paths.clone()));
        let publisher = key_id(&self.publisher)?;
        let delegations = Delegations {
            keys: HashMap::from([(publisher.clone().into(), self.publisher.public())]),
            roles: [&catalog_role]
                .into_iter()
                .chain(&revocations)
                .chain(&self.other_roles)
                .map(|(name, paths)| {
                    let paths = paths.iter().map(PathPattern::new);
                    Ok(DelegatedRole {
                        name: name.clone(),
                        keyids: vec![publisher.clone().into()],
                        threshold: NonZeroU64::MIN,
                        paths: PathSet::Paths(paths.collect::<std::result::Result<_, _>>()?),
                        terminating: true,
                        targets: None,
                    })
                })
                .collect::<Result<_>>()?,
        };
        let issued = Time::try_from(edition.issued)?.to_string();
        let describe = |bytes: &[u8]| -> Result<Target> {
            Ok(Target {
                length: bytes.len() as u64,
                hashes: Hashes {
                    sha256: serde_json::from_value(deckly_catalog::sha256(bytes).into())?,
                    _extra: HashMap::new(),
                },
                custom: HashMap::from([(ISSUED.into(), issued.clone().into())]),
                _extra: HashMap::new(),
            })
        };
        let entry = describe(&edition.catalog)?;
        let mut targets = Targets::new(SPEC.into(), offline, self.expires);
        targets.delegations = Some(delegations.clone());
        if self.targets_list_catalog {
            targets.add_target(TargetName::new(CATALOG_FILE)?, entry.clone());
        }
        let targets = Document::new(targets, holder.clone(), &self.targets)?;
        let mut meta = HashMap::from([("targets.json".into(), self.describe(&targets))]);
        let mut files = Files::from([named(CATALOG_FILE, &edition.catalog), targets.file()]);
        if revocations.is_some() {
            files.extend([named(REVOCATIONS_FILE, &edition.revocations)]);
        }

        let catalog = [CATALOG_FILE.to_string()];
        let revoked = [REVOCATIONS_FILE.to_string()];
        let revocations = revocations.iter().map(|(name, _)| (name, &revoked[..]));
        let others = self
            .other_roles
            .iter()
            .map(|(name, l)| (name, l.as_slice()));
        for (name, listed) in [(&catalog_role.0, &catalog[..])]
            .into_iter()
            .chain(revocations)
            .chain(others)
        {
            let mut role = Targets::new(SPEC.into(), generation, self.expires);
            role.delegations = None;
            for path in listed {
                let entry = match path.as_str() {
                    REVOCATIONS_FILE => describe(&edition.revocations)?,
                    _ => entry.clone(),
                };
                role.add_target(TargetName::new(path)?, entry);
            }
            let role = DelegatedTargets {
                name: name.clone(),
                targets: role,
            };
            let holder = KeyHolder::Delegations(delegations.clone());
            let role = Document::new(role, holder, &self.publisher)?;
            meta.insert(format!("{name}.json"), self.describe(&role));
            files.extend([role.file()]);
        }

        let snapshot_version = self.snapshot_version.and_then(NonZeroU64::new);
        let snapshot_version = snapshot_version.unwrap_or(version);
        let mut snapshot = Snapshot::new(SPEC.into(), snapshot_version, expires);
        snapshot.meta = meta;
        if let Some(value) = &self.extension {
            snapshot._extra.insert("extension".into(), value.clone());
        }
        let snapshot = Document::new(snapshot, holder.clone(), self.snapshot_key())?;
        let mut timestamp = Timestamp::new(SPEC.into(), version, expires);
        timestamp.meta = HashMap::from([("snapshot.json".into(), self.describe(&snapshot))]);
        if let Some(value) = &self.extension {
            timestamp._extra.insert("extension".into(), value.clone());
        }
        let timestamp = Document::new(timestamp, holder, self.timestamp_key())?;
        files.extend([snapshot.file(), timestamp.file()]);
        for (n, issued) in self.issued.iter().enumerate() {
            files.insert(format!("trust/{}.root.json", n + 1), issued.bytes.clone());
        }
        Ok(files)
    }

    fn describe(&self, document: &Document) -> Metafile {
        let hashes = Hashes {
            sha256: document.sha256.clone(),
            _extra: HashMap::new(),
        };
        Metafile {
            length: Some(document.bytes.len() as u64),
            hashes: (!self.omit_hashes).then_some(hashes),
            version: document.version,
            _extra: HashMap::new(),
        }
    }

    fn snapshot_key(&self) -> &TestKey {
        self.snapshot.as_ref().unwrap_or(&self.publisher)
    }

    fn timestamp_key(&self) -> &TestKey {
        self.timestamp.as_ref().unwrap_or(&self.publisher)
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
            consistent_snapshot: !self.inconsistent,
            version: NonZeroU64::new(version).ok_or("version 0")?,
            expires: self.expires,
            keys: [
                &self.root,
                &self.targets,
                self.snapshot_key(),
                self.timestamp_key(),
            ]
            .into_iter()
            .map(|key| Ok((key_id(key)?.into(), key.public())))
            .collect::<Result<_>>()?,
            roles: HashMap::from([
                (RoleType::Root, keys(&self.root)?),
                (RoleType::Targets, keys(&self.targets)?),
                (RoleType::Snapshot, keys(self.snapshot_key())?),
                (RoleType::Timestamp, keys(self.timestamp_key())?),
            ]),
            _extra: HashMap::from([(ENVIRONMENT.into(), self.environment.clone().into())]),
        })
    }
}

const SPEC: &str = "1.0.0";

/// A file as it is published: under the hash of its content.
fn named(name: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    let sha256 = deckly_catalog::sha256(bytes);
    (format!("{sha256}.{name}"), bytes.to_vec())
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

/// A signed document as it is published.
struct Document {
    name: String,
    version: NonZeroU64,
    sha256: Decoded<Hex>,
    bytes: Vec<u8>,
}

impl Document {
    fn new<T: Role + 'static>(role: T, holder: KeyHolder, key: &TestKey) -> Result<Self> {
        let name = role.filename(true);
        let version = role.version();
        // A `Value` sorts the fields, which `tough` has in random order.
        let sorted = serde_json::to_value(sign(role, holder, key)?.signed())?;
        let bytes = serde_json::to_vec_pretty(&sorted)?;
        Ok(Self {
            name,
            version,
            sha256: serde_json::from_value(deckly_catalog::sha256(&bytes).into())?,
            bytes,
        })
    }

    fn file(&self) -> (String, Vec<u8>) {
        (format!("trust/{}", self.name), self.bytes.clone())
    }
}
