//! Verification by `tough`, an implementation of The Update Framework. This
//! module only gives it files and picks the catalog out of the result.

use crate::{CATALOG_ROLE, ISSUED, Snapshot, TrustRoot};
use deckly_catalog::limits::MAX_CATALOG_BYTES;
use deckly_catalog::{CATALOG_FILE, Catalog};
use jiff::Timestamp as Time;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use tough::schema::{PathPattern, PathSet, RoleType, Root, Signed};
use tough::{
    Bytes, ExpirationEnforcement, IntoVec, Limits, RepositoryLoader, TargetName, Transport,
    TransportError, TransportErrorKind, TransportStream,
};
use url::Url;

/// Largest signed document around the catalog.
pub const MAX_METADATA_BYTES: u64 = 64 * 1024;
/// Roots that can follow the pinned one.
pub const MAX_ROOT_UPDATES: u64 = 256;

/// `tough` works with addresses. This one only marks our relative paths.
const BASE: &str = "https://catalog.invalid/";
const TRUST: &str = "trust/";
/// The end of a root's path, after its version.
pub const ROOT: &str = ".root.json";

/// Files by their path relative to the catalog's base address.
pub type Files = BTreeMap<String, Vec<u8>>;

/// The verified files, with what they say.
pub struct Verified {
    pub snapshot: Snapshot,
    /// The newest root, which the next check starts from.
    pub root: TrustRoot,
    /// The root replaced the keys that say what is current. What they said
    /// before no longer counts, so that the owner can recover from a thief
    /// who used up the generation numbers.
    pub signer_replaced: bool,
    /// Every file that was loaded, unchanged.
    pub files: Files,
}

/// A file the worker thread needs, and where to send it.
struct Request {
    path: String,
    reply: mpsc::Sender<Result<Option<Vec<u8>>, String>>,
}

/// Verifies the snapshot behind `fetch`, starting from `root`. The folder
/// `known` has what `tough` remembers of the snapshot before.
pub fn verify<F>(
    root: &TrustRoot,
    known: &Path,
    expiry: ExpirationEnforcement,
    mut fetch: F,
) -> Result<Verified, String>
where
    F: FnMut(&str, u64) -> Result<Option<Vec<u8>>, String>,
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
            let max = limit(&path);
            let result = fetch(&path, max).and_then(|file| match file {
                Some(bytes) if bytes.len() as u64 > max => {
                    Err(format!("it is larger than {max} bytes"))
                }
                file => Ok(file),
            });
            match &result {
                Ok(Some(bytes)) => drop(files.insert(path, bytes.clone())),
                // The newest root is the one without a next one.
                Ok(None) if path.ends_with(ROOT) => {}
                Ok(None) => failed = Some(format!("{path}: not found")),
                Err(e) => failed = Some(format!("{path}: {e}")),
            }
            // The worker is gone only when it has failed.
            let _ = reply.send(result);
        }
        let (snapshot, newest) = worker
            .join()
            .map_err(|_| "the verification stopped unexpectedly".to_string())?
            .map_err(|e| failed.unwrap_or(e))?;
        let path = format!("{TRUST}{}{ROOT}", newest.version);
        let keys = |root: &Root| {
            [RoleType::Timestamp, RoleType::Snapshot]
                .map(|role| root.keys(role).cloned().collect::<Vec<_>>())
        };
        let before: Signed<Root> =
            serde_json::from_slice(&root.bytes).map_err(|e| e.to_string())?;
        Ok(Verified {
            snapshot,
            root: TrustRoot {
                environment: root.environment,
                bytes: files.get(&path).unwrap_or(&root.bytes).clone(),
            },
            signer_replaced: keys(&before.signed) != keys(&newest),
            files,
        })
    })
}

fn limit(path: &str) -> u64 {
    if path.starts_with(TRUST) {
        MAX_METADATA_BYTES
    } else {
        MAX_CATALOG_BYTES
    }
}

async fn load(
    root: &TrustRoot,
    known: &Path,
    expiry: ExpirationEnforcement,
    requests: Requests,
) -> Result<(Snapshot, Root), String> {
    let base = Url::parse(BASE).map_err(|e| e.to_string())?;
    let trust = base.join(TRUST).map_err(|e| e.to_string())?;
    let repository = RepositoryLoader::new(&root.bytes, trust, base)
        .transport(requests)
        .datastore(known)
        .expiration_enforcement(expiry)
        .limits(Limits {
            max_root_size: MAX_METADATA_BYTES,
            max_targets_size: MAX_METADATA_BYTES,
            max_timestamp_size: MAX_METADATA_BYTES,
            max_snapshot_size: MAX_METADATA_BYTES,
            max_root_updates: MAX_ROOT_UPDATES,
        })
        .load()
        .await
        .map_err(describe)?;
    let newest = &repository.root().signed;
    root.environment.check(newest)?;

    let targets = &repository.targets().signed;
    let role = targets
        .delegations
        .iter()
        .flat_map(|d| &d.roles)
        .find(|role| role.name == CATALOG_ROLE)
        .ok_or("no publisher may sign the catalog")?;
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
    // `tough` looks in the other roles too, which have no say in this.
    if !targets
        .find_target(&name, false)
        .is_ok_and(|found| std::ptr::eq(found, entry))
    {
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
        newest.expires,
        targets.expires,
        publisher.signed.expires,
        repository.snapshot().signed.expires,
    ]
    .into_iter()
    .fold(repository.timestamp().signed.expires, Time::min);
    let snapshot = Snapshot {
        catalog: Catalog::parse(&bytes)?,
        bytes,
        generation: publisher.signed.version.get(),
        issued: issued.into(),
        expires: expires.into(),
    };
    Ok((snapshot, newest.clone()))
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
