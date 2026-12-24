//! Checks a planned host the way Deckly's client will, with `tough`, before
//! anything is written: a publication that clients refuse must not replace
//! the one they read now.
//!
//! This is a check for the publisher, not the client: it starts from the
//! host's own first root, and trusts no fixed one.

use crate::publish::{
    Contents, Files, MAX_DOCUMENT_BYTES, PUBLISH_AGAIN, SIGNED, TIMESTAMP, TRUST, host_file, local,
};
use deckly_catalog::limits::MAX_CATALOG_BYTES;
use deckly_catalog::{REVOCATIONS_FILE, Revocations};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;
use tough::schema::{PathPattern, PathSet, RoleType, Root, Target, Targets};
use tough::{
    Bytes, ExpirationEnforcement, IntoVec, Limits, Repository, RepositoryLoader, TargetName,
    Transport, TransportError, TransportErrorKind, TransportStream,
};
use url::Url;

/// `tough` works with addresses. This one only marks our relative paths.
const BASE: &str = "https://catalog.invalid/";
/// Clients follow 256 roots after the pinned one. `tough` stops with an
/// error once it has followed this many, before it looks for another, so it
/// gets one more; the publisher limits the number of roots itself.
const MAX_ROOT_UPDATES: u64 = 257;

// The limits of `deckly-trust`, in `docs/signed-snapshots.md`.
/// Documents of one snapshot besides roots.
const MAX_DOCUMENTS: usize = 16;
/// How far a client's clock may be behind the publisher's.
const MAX_CLOCK_ERROR: jiff::SignedDuration = jiff::SignedDuration::from_mins(10);
/// How long a publication may stay current.
const MAX_FRESHNESS: jiff::SignedDuration = jiff::SignedDuration::from_hours(30 * 24);
/// The clients that a root may be for.
const ENVIRONMENTS: [&str; 2] = ["production", "test"];

/// Verifies the host as it would be with `uploads` added: as a client that
/// read the host's current publication sees it, if there is one, and as a
/// client that starts now.
pub fn check(
    site: &Path,
    uploads: &Files,
    published: bool,
    contents: &Contents,
) -> Result<(), String> {
    let planned = Host {
        site: Arc::new(site.to_path_buf()),
        uploads: Arc::new(uploads.clone()),
        roots: None,
    };
    let first = planned
        .read(&format!("{TRUST}1.root.json"))?
        .ok_or("there is no first root")?;
    tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(async {
            if published {
                let (known, newest, old) = current(&planned, &first).await?;
                let next = load(&newest, planned.clone(), known.path(), Safe)
                    .await
                    .map_err(|e| format!("clients that read the host now would refuse it: {e}"))?;
                rules(&next, &planned, contents)
                    .await
                    .map_err(|e| format!("clients would refuse the publication: {e}"))?;
                keeps_revocations(&old, &next, contents)
                    .await
                    .map_err(|e| format!("clients would refuse the publication: {e}"))?;
            }
            let known = folder()?;
            let fresh = load(&first, planned.clone(), known.path(), Safe)
                .await
                .map_err(|e| format!("new clients would refuse the publication: {e}"))?;
            rules(&fresh, &planned, contents)
                .await
                .map_err(|e| format!("clients would refuse the publication: {e}"))
        })
}

use ExpirationEnforcement::{Safe, Unsafe};

/// What a client that read the host's current publication knows, and the
/// newest root that it trusts. A run that stopped may have left newer roots,
/// which that publication does not verify with: they are left out, newest
/// first, until it does.
///
/// When the host's current publication is published again, its files that
/// never change are put in place first: that repairs a host that lost one.
/// Another publication never hides such a loss, even if it has the file too.
async fn current(planned: &Host, first: &[u8]) -> Result<(TempDir, Vec<u8>, Repository), String> {
    // The timestamp is only uploaded when the host has another one.
    let again = !planned.uploads.contains_key(TIMESTAMP);
    let lasting = planned
        .uploads
        .iter()
        .filter(|(path, _)| again && !path.ends_with(".root.json"));
    let host = Host {
        uploads: Arc::new(lasting.map(|(p, b)| (p.clone(), b.clone())).collect()),
        ..planned.clone()
    };
    let mut roots = 1;
    while roots <= MAX_ROOT_UPDATES
        && host
            .read(&format!("{TRUST}{}.root.json", roots + 1))?
            .is_some()
    {
        roots += 1;
    }
    let mut first_error = None;
    for roots in (1..=roots).rev() {
        let host = Host {
            roots: Some(roots),
            ..host.clone()
        };
        let known = folder()?;
        // Its dates do not matter: what counts is what clients saw.
        match load(first, host.clone(), known.path(), Unsafe).await {
            Ok(repository) => {
                let newest = host
                    .read(&format!("{TRUST}{roots}.root.json"))?
                    .ok_or("the host's newest root is missing")?;
                return Ok((known, newest, repository));
            }
            Err(e) => drop(first_error.get_or_insert(e)),
        }
    }
    let error = first_error.unwrap_or_default();
    Err(format!(
        "the host's current publication does not verify: {error}. {PUBLISH_AGAIN}"
    ))
}

async fn load(
    root: &[u8],
    host: Host,
    known: &Path,
    expiry: ExpirationEnforcement,
) -> Result<Repository, String> {
    let base = Url::parse(BASE).map_err(|e| e.to_string())?;
    let trust = base.join(TRUST).map_err(|e| e.to_string())?;
    RepositoryLoader::new(&root, trust, base)
        .transport(host)
        .datastore(known)
        .expiration_enforcement(expiry)
        .limits(Limits {
            max_root_size: MAX_DOCUMENT_BYTES,
            max_targets_size: MAX_DOCUMENT_BYTES,
            max_timestamp_size: MAX_DOCUMENT_BYTES,
            max_snapshot_size: MAX_DOCUMENT_BYTES,
            max_root_updates: MAX_ROOT_UPDATES,
        })
        .load()
        .await
        .map_err(describe)
}

/// What Deckly's client asks beyond TUF, which `tough` has checked: one
/// list, so that the publisher refuses everything that clients refuse.
/// `planned` has every root; `repository` was loaded from it.
async fn rules(repository: &Repository, planned: &Host, contents: &Contents) -> Result<(), String> {
    // Every root, not only the newest, is for one kind of client and asks
    // for consistent snapshots.
    let mut environment = None;
    for n in 1.. {
        let path = format!("{TRUST}{n}.root.json");
        let Some(bytes) = planned.read(&path)? else {
            break;
        };
        let root: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("{path}: {e}"))?;
        let field = |name| root.get("signed").and_then(|signed| signed.get(name));
        if field("consistent_snapshot").and_then(|v| v.as_bool()) != Some(true) {
            return Err(format!("{path} does not ask for consistent snapshots"));
        }
        let named = field("x-deckly-environment")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if !ENVIRONMENTS.contains(&named.as_str()) {
            return Err(format!("{path} is for neither production nor test"));
        }
        if *environment.get_or_insert_with(|| named.clone()) != named {
            return Err(format!("{path} is for another environment"));
        }
    }

    // Each document is listed with its hash.
    let listed = [
        &repository.timestamp().signed.meta,
        &repository.snapshot().signed.meta,
    ];
    if let Some((name, _)) = listed
        .into_iter()
        .flatten()
        .find(|(_, meta)| meta.hashes.is_none())
    {
        return Err(format!("{name} is listed without its hash"));
    }
    // At most 16 documents: the timestamp, the snapshot and what it lists.
    let documents = 2 + repository.snapshot().signed.meta.len();
    if documents > MAX_DOCUMENTS {
        return Err(format!(
            "{documents} documents; clients load at most {MAX_DOCUMENTS}"
        ));
    }

    let targets = &repository.targets().signed;
    let [(publisher, entry), (revoker, _)] = [
        signed_by(targets, SIGNED[0])?,
        signed_by(targets, SIGNED[1])?,
    ];

    // Dates: issued, not ahead of the clock, before everything expires; not
    // expired, and current for at most 30 days.
    let issued = entry.custom.get("issued").and_then(|v| v.as_str());
    let issued: jiff::Timestamp = issued
        .and_then(|text| text.parse().ok())
        .ok_or("the catalog has no issue time")?;
    let expires = [
        repository.root().signed.expires,
        targets.expires,
        publisher.expires,
        revoker.expires,
        repository.snapshot().signed.expires,
    ]
    .into_iter()
    .fold(repository.timestamp().signed.expires, jiff::Timestamp::min);
    let now = jiff::Timestamp::now();
    let date = |time: jiff::Timestamp, by| time.checked_add(by).map_err(|e| e.to_string());
    if issued > date(now, MAX_CLOCK_ERROR)? {
        return Err(format!("the catalog is issued in the future, at {issued}"));
    }
    if expires <= now {
        return Err("the publication has expired".into());
    }
    if issued >= expires {
        return Err("the catalog was issued after it expires".into());
    }
    if expires > date(now, MAX_FRESHNESS)? {
        return Err(format!(
            "the publication stays current until {expires}; clients accept at most 30 days"
        ));
    }

    // The files are the generated ones, which this program could parse.
    for ((_, file), content) in SIGNED.iter().zip(contents) {
        if read(repository, file).await? != *content {
            return Err(format!("the signed {file} is not the generated one"));
        }
    }
    Ok(())
}

/// What the only role with this name signed, and its entry for its file. It
/// may sign nothing else, and no other role signs that file.
fn signed_by<'a>(
    targets: &'a Targets,
    (name, file): (&str, &str),
) -> Result<(&'a Targets, &'a Target), String> {
    let roles: Vec<_> = targets
        .delegations
        .iter()
        .flat_map(|d| &d.roles)
        .filter(|role| role.name == name)
        .collect();
    let [role] = roles.as_slice() else {
        return Err(format!("there has to be exactly one {name}"));
    };
    let only_file = matches!(&role.paths, PathSet::Paths(paths)
        if paths.iter().map(PathPattern::value).eq([file]));
    if !only_file {
        return Err(format!("{name} may sign more than {file}"));
    }
    let target = TargetName::new(file).map_err(|e| e.to_string())?;
    if targets
        .targets_iter()
        .filter(|(n, _)| **n == target)
        .count()
        != 1
    {
        return Err(format!("{file} is not signed by exactly one role"));
    }
    let signed = role
        .targets
        .as_ref()
        .ok_or_else(|| format!("{name} signed nothing"))?;
    let entry = signed.signed.targets.get(&target);
    Ok((
        &signed.signed,
        entry.ok_or_else(|| format!("{name} does not sign {file}"))?,
    ))
}

/// Clients never let the same signer take a revocation back.
async fn keeps_revocations(
    old: &Repository,
    new: &Repository,
    [_, revocations]: &Contents,
) -> Result<(), String> {
    if !same_signers(&old.root().signed, &new.root().signed) {
        return Ok(());
    }
    let old = read(old, REVOCATIONS_FILE)
        .await
        .map_err(|e| format!("the host's {REVOCATIONS_FILE}: {e}. {PUBLISH_AGAIN}"))?;
    let old = Revocations::parse(&old)?;
    match Revocations::parse(revocations)?.missing_from(&old) {
        Some(gone) => Err(format!(
            "the revocation of {} {} is missing",
            gone.id, gone.version
        )),
        None => Ok(()),
    }
}

/// Whether both roots trust the same keys for what is current.
fn same_signers(old: &Root, new: &Root) -> bool {
    [RoleType::Timestamp, RoleType::Snapshot]
        .into_iter()
        .all(|role| {
            let keys = old.roles.get(&role);
            keys == new.roles.get(&role)
                && keys.is_none_or(|keys| {
                    let mut ids = keys.keyids.iter();
                    ids.all(|id| old.keys.get(id) == new.keys.get(id))
                })
        })
}

async fn read(repository: &Repository, file: &str) -> Result<Vec<u8>, String> {
    let target = TargetName::new(file).map_err(|e| e.to_string())?;
    repository
        .read_target(&target)
        .await
        .map_err(describe)?
        .ok_or_else(|| format!("{file} is missing"))?
        .into_vec()
        .await
        .map_err(describe)
}

/// A short message without the address that only we use.
fn describe(error: tough::error::Error) -> String {
    format!("{:.300}", error.to_string().replace(BASE, ""))
}

fn folder() -> Result<TempDir, String> {
    TempDir::new().map_err(|e| format!("no temporary folder: {e}"))
}

/// The host's files, with the planned uploads in place.
#[derive(Clone, Debug)]
struct Host {
    site: Arc<PathBuf>,
    uploads: Arc<Files>,
    /// Roots after this number are not there.
    roots: Option<u64>,
}

impl Host {
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let root = path
            .strip_prefix(TRUST)
            .and_then(|name| name.strip_suffix(".root.json"))
            .and_then(|n| n.parse::<u64>().ok());
        if root.zip(self.roots).is_some_and(|(n, max)| n > max) {
            return Ok(None);
        }
        if let Some(bytes) = self.uploads.get(path) {
            return Ok(Some(bytes.clone()));
        }
        let local = local(&self.site, path).ok_or_else(|| format!("{path}: not a plain path"))?;
        let max = if path.starts_with(TRUST) {
            MAX_DOCUMENT_BYTES
        } else {
            MAX_CATALOG_BYTES
        };
        host_file(&local, max).map_err(|e| format!("{path} on the host: {e}"))
    }
}

#[tough::async_trait]
impl Transport for Host {
    async fn fetch(&self, url: Url) -> Result<TransportStream, TransportError> {
        let path = url.path().trim_start_matches('/');
        let item = match self.read(path) {
            Ok(Some(bytes)) => Ok(Bytes::from(bytes)),
            Ok(None) => Err(TransportError::new(TransportErrorKind::FileNotFound, &url)),
            Err(e) => Err(TransportError::new_with_cause(
                TransportErrorKind::Other,
                &url,
                e,
            )),
        };
        // An error in the stream, not here: `tough` takes any error here as
        // "there is no newer root".
        Ok(Box::pin(futures::stream::iter([item])))
    }
}
