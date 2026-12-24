//! Verification by `tough`, an implementation of The Update Framework. This
//! module only gives it files and picks the catalog and the revocations out
//! of the result.

use crate::{CATALOG_ROLE, ISSUED, REVOCATIONS_ROLE, Snapshot, TrustRoot};
use deckly_catalog::limits::{MAX_CATALOG_BYTES, MAX_REVOCATIONS_BYTES};
use deckly_catalog::{CATALOG_FILE, Catalog, REVOCATIONS_FILE, Revocations};
use jiff::Timestamp as Time;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use tough::schema::{PathPattern, PathSet, Target, Targets};
use tough::{
    Bytes, ExpirationEnforcement, IntoVec, Limits, Repository, RepositoryLoader, TargetName,
    Transport, TransportError, TransportErrorKind, TransportStream,
};
use url::Url;

/// Largest signed document around the catalog.
pub const MAX_METADATA_BYTES: u64 = 64 * 1024;
/// Documents of one snapshot, without roots. `tough` loads every role that
/// is delegated, and their number is not limited by their size.
pub const MAX_DOCUMENTS: usize = 16;
/// Roots that can follow the pinned one, in all refreshes together.
pub const MAX_ROOTS: usize = 256;

/// `tough` works with addresses. This one only marks our relative paths.
const BASE: &str = "https://catalog.invalid/";
pub const TRUST: &str = "trust/";
/// The end of a root's path, after its version.
const ROOT: &str = ".root.json";

/// Files by their path relative to the catalog's base address.
pub type Files = BTreeMap<String, Vec<u8>>;

/// A file the worker thread needs, and where to send it.
struct Request {
    path: String,
    reply: mpsc::Sender<Result<Option<Vec<u8>>, String>>,
}

/// The path of the root after `root`.
pub fn next_root(root: &TrustRoot) -> String {
    format!("{TRUST}{}{ROOT}", root.next_version())
}

/// Reads a file, but never more than what is allowed for its path.
pub fn read_limited(path: &str, source: impl Read) -> Result<Vec<u8>, String> {
    let max = if path.starts_with(TRUST) {
        MAX_METADATA_BYTES
    } else if path.ends_with(REVOCATIONS_FILE) {
        MAX_REVOCATIONS_BYTES
    } else {
        MAX_CATALOG_BYTES
    };
    let mut bytes = Vec::new();
    source
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err(format!("it is larger than {max} bytes"));
    }
    Ok(bytes)
}

/// Verifies the snapshot behind `fetch` with `root`, which has to be the
/// newest one. The folder `known` has the documents that it has to follow,
/// and gets those that were verified, also when a later one fails. Returns
/// every file that was loaded, unchanged.
pub fn verify<F>(
    root: &TrustRoot,
    known: &Path,
    expiry: ExpirationEnforcement,
    mut fetch: F,
) -> Result<(Snapshot, Files), String>
where
    F: FnMut(&str) -> Result<Option<Vec<u8>>, String>,
{
    let (requests, incoming) = mpsc::channel();
    // `tough` is asynchronous and keeps its transport, while `fetch` may
    // borrow from the caller. So `tough` gets a thread, and `fetch` stays.
    thread::scope(|scope| {
        let worker = scope.spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .map_err(|e| e.to_string())?
                .block_on(load(root, known, expiry, Requests(requests)))
        });
        let mut files = Files::new();
        let mut failed = None;
        for Request { path, reply } in incoming {
            // The caller has already looked for newer roots.
            let result = if path.ends_with(ROOT) {
                Ok(None)
            } else if let Some(bytes) = files.get(&path) {
                // A repeated delegation must not cost another download.
                Ok(Some(bytes.clone()))
            } else {
                let result = if path.starts_with(TRUST) && files.len() >= MAX_DOCUMENTS {
                    Err(format!("more than {MAX_DOCUMENTS} documents"))
                } else {
                    fetch(&path)
                };
                match &result {
                    Ok(Some(bytes)) => drop(files.insert(path, bytes.clone())),
                    Ok(None) => failed = Some(format!("{path}: not found")),
                    Err(e) => failed = Some(format!("{path}: {e}")),
                }
                result
            };
            // The worker is gone only when it has failed.
            let _ = reply.send(result);
        }
        let snapshot = worker
            .join()
            .map_err(|_| "the verification stopped unexpectedly".to_string())?
            .map_err(|e| failed.unwrap_or(e))?;
        Ok((snapshot, files))
    })
}

async fn load(
    root: &TrustRoot,
    known: &Path,
    expiry: ExpirationEnforcement,
    requests: Requests,
) -> Result<Snapshot, String> {
    let base = Url::parse(BASE).map_err(|e| e.to_string())?;
    let trust = base.join(TRUST).map_err(|e| e.to_string())?;
    let repository = RepositoryLoader::new(&root.bytes(), trust, base)
        .transport(requests)
        .datastore(known)
        .expiration_enforcement(expiry)
        .limits(Limits {
            max_root_size: MAX_METADATA_BYTES,
            max_targets_size: MAX_METADATA_BYTES,
            max_timestamp_size: MAX_METADATA_BYTES,
            max_snapshot_size: MAX_METADATA_BYTES,
            max_root_updates: 1,
        })
        .load()
        .await
        .map_err(describe)?;

    // A version stands for one content only because of the hashes. TUF leaves
    // them out if the host can be trusted with that.
    let listed = [
        &repository.timestamp().signed.meta,
        &repository.snapshot().signed.meta,
    ];
    if let Some((name, _)) = listed
        .into_iter()
        .flatten()
        .find(|(_, meta)| meta.hashes.is_none())
    {
        return Err(format!("{name} is listed with no hash"));
    }

    let targets = &repository.targets().signed;
    let (publisher, entry) = signed_by(targets, CATALOG_ROLE, CATALOG_FILE)?;
    let (revoker, _) = signed_by(targets, REVOCATIONS_ROLE, REVOCATIONS_FILE)?;
    let issued: Time = entry
        .custom
        .get(ISSUED)
        .and_then(|v| v.as_str())
        .and_then(|text| text.parse().ok())
        .ok_or("the catalog has no issue time")?;
    let bytes = file(&repository, CATALOG_FILE).await?;
    let revocations = Revocations::parse(&file(&repository, REVOCATIONS_FILE).await?)?;
    let expires = [
        repository.root().signed.expires,
        targets.expires,
        publisher.expires,
        revoker.expires,
        repository.snapshot().signed.expires,
    ]
    .into_iter()
    .fold(repository.timestamp().signed.expires, Time::min);
    Ok(Snapshot {
        catalog: Catalog::parse(&bytes)?,
        bytes,
        revocations,
        generation: publisher.version.get(),
        issued: issued.into(),
        expires: expires.into(),
    })
}

/// What the only role with this name signed, and its entry for `file`. The
/// role may sign that file and no other, and no other role may list it.
fn signed_by<'a>(
    targets: &'a Targets,
    name: &str,
    file: &str,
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
    let signed = role
        .targets
        .as_ref()
        .ok_or_else(|| format!("{name} signed nothing"))?;
    let target = TargetName::new(file).map_err(|e| e.to_string())?;
    let entry = signed
        .signed
        .targets
        .get(&target)
        .ok_or_else(|| format!("{name} did not sign {file}"))?;
    // `tough` takes the first role that lists it, whichever that is.
    if targets
        .targets_iter()
        .filter(|(n, _)| **n == target)
        .count()
        != 1
    {
        return Err(format!("{file} is also signed by another role"));
    }
    Ok((&signed.signed, entry))
}

async fn file(repository: &Repository, name: &str) -> Result<Vec<u8>, String> {
    let target = TargetName::new(name).map_err(|e| e.to_string())?;
    repository
        .read_target(&target)
        .await
        .map_err(describe)?
        .ok_or_else(|| format!("{name} is missing"))?
        .into_vec()
        .await
        .map_err(describe)
}

/// A short message without the address that only we use.
fn describe(error: tough::error::Error) -> String {
    format!("{:.300}", error.to_string().replace(BASE, ""))
}

/// Passes what `tough` wants to load to the thread that has `fetch`.
#[derive(Clone, Debug)]
struct Requests(mpsc::Sender<Request>);

#[tough::async_trait]
impl Transport for Requests {
    async fn fetch(&self, url: Url) -> Result<TransportStream, TransportError> {
        let path = url.path().trim_start_matches('/').to_string();
        let (reply, answer) = mpsc::channel();
        // Waiting blocks this thread, which has nothing else to do.
        let result = match self.0.send(Request { path, reply }) {
            Ok(()) => answer.recv().unwrap_or_else(|e| Err(e.to_string())),
            Err(e) => Err(e.to_string()),
        };
        let item = match result {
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
