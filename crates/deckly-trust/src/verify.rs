//! Verification by `tough`, an implementation of The Update Framework. This
//! module only gives it files and picks the catalog out of the result.

use crate::{CATALOG_ROLE, ISSUED, Snapshot, TrustRoot};
use deckly_catalog::limits::MAX_CATALOG_BYTES;
use deckly_catalog::{CATALOG_FILE, Catalog};
use jiff::Timestamp as Time;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use tough::schema::{PathPattern, PathSet};
use tough::{
    Bytes, ExpirationEnforcement, IntoVec, Limits, RepositoryLoader, TargetName, Transport,
    TransportError, TransportErrorKind, TransportStream,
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
    let publishers: Vec<_> = targets
        .delegations
        .iter()
        .flat_map(|d| &d.roles)
        .filter(|role| role.name == CATALOG_ROLE)
        .collect();
    let [role] = publishers.as_slice() else {
        return Err("there has to be exactly one publisher of the catalog".into());
    };
    let only_catalog = matches!(&role.paths, PathSet::Paths(paths)
        if paths.iter().map(PathPattern::value).eq([CATALOG_FILE]));
    if !only_catalog {
        return Err("the publisher may sign more than the catalog".into());
    }
    let publisher = role
        .targets
        .as_ref()
        .ok_or("the publisher signed nothing")?;
    let name = TargetName::new(CATALOG_FILE).map_err(|e| e.to_string())?;
    let entry = publisher
        .signed
        .targets
        .get(&name)
        .ok_or("the publisher did not sign a catalog")?;
    // `tough` takes the first role that lists it, whichever that is.
    if targets.targets_iter().filter(|(n, _)| **n == name).count() != 1 {
        return Err("the catalog is also signed by another role".into());
    }
    let issued: Time = entry
        .custom
        .get(ISSUED)
        .and_then(|v| v.as_str())
        .and_then(|text| text.parse().ok())
        .ok_or("the catalog has no issue time")?;
    let bytes = repository
        .read_target(&name)
        .await
        .map_err(describe)?
        .ok_or("the catalog is missing")?
        .into_vec()
        .await
        .map_err(describe)?;
    let expires = [
        repository.root().signed.expires,
        targets.expires,
        publisher.signed.expires,
        repository.snapshot().signed.expires,
    ]
    .into_iter()
    .fold(repository.timestamp().signed.expires, Time::min);
    Ok(Snapshot {
        catalog: Catalog::parse(&bytes)?,
        bytes,
        generation: publisher.signed.version.get(),
        issued: issued.into(),
        expires: expires.into(),
    })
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
