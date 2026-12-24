//! Checks a planned host the way Deckly's client will, with `tough`, before
//! anything is written: a publication that clients refuse must not replace
//! the one they read now.
//!
//! This is a check for the publisher, not the client: it starts from the
//! host's own first root, and trusts no fixed one.

use crate::publish::{Files, MAX_DOCUMENT_BYTES, PUBLISHER, TRUST, host_file, local};
use deckly_catalog::CATALOG_FILE;
use deckly_catalog::limits::MAX_CATALOG_BYTES;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;
use tough::schema::{PathPattern, PathSet};
use tough::{
    Bytes, ExpirationEnforcement, IntoVec, Limits, Repository, RepositoryLoader, TargetName,
    Transport, TransportError, TransportErrorKind, TransportStream,
};
use url::Url;

/// `tough` works with addresses. This one only marks our relative paths.
const BASE: &str = "https://catalog.invalid/";
/// The pinned root and the 256 that clients follow after it.
const MAX_ROOT_UPDATES: u64 = 256;

/// Verifies the host as it would be with `uploads` added: as a client that
/// read the host's current publication sees it, if there is one, and as a
/// client that starts now.
pub fn check(site: &Path, uploads: &Files, published: bool, catalog: &[u8]) -> Result<(), String> {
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
                let (known, newest) = current(&planned, &first).await?;
                let next = load(&newest, planned.clone(), known.path(), Safe)
                    .await
                    .map_err(|e| format!("clients that read the host now would refuse it: {e}"))?;
                deckly(&next, catalog)
                    .await
                    .map_err(|e| format!("clients would refuse the publication: {e}"))?;
            }
            let known = folder()?;
            let fresh = load(&first, planned, known.path(), Safe)
                .await
                .map_err(|e| format!("new clients would refuse the publication: {e}"))?;
            deckly(&fresh, catalog)
                .await
                .map_err(|e| format!("clients would refuse the publication: {e}"))
        })
}

use ExpirationEnforcement::{Safe, Unsafe};

/// What a client that read the host's current publication knows, and the
/// newest root that it trusts. A run that stopped may have left newer roots,
/// which that publication does not verify with: they are left out, newest
/// first, until it does.
async fn current(planned: &Host, first: &[u8]) -> Result<(TempDir, Vec<u8>), String> {
    let host = Host {
        uploads: Arc::default(),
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
            Ok(_) => {
                let newest = host
                    .read(&format!("{TRUST}{roots}.root.json"))?
                    .ok_or("the host's newest root is missing")?;
                return Ok((known, newest));
            }
            Err(e) => drop(first_error.get_or_insert(e)),
        }
    }
    let error = first_error.unwrap_or_default();
    Err(format!(
        "the host's current publication does not verify: {error}"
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

/// What Deckly's client asks beyond TUF: one publisher that signs only the
/// catalog, with its issue time, and the catalog that was generated.
async fn deckly(repository: &Repository, catalog: &[u8]) -> Result<(), String> {
    let targets = &repository.targets().signed;
    let publishers: Vec<_> = targets
        .delegations
        .iter()
        .flat_map(|d| &d.roles)
        .filter(|role| role.name == PUBLISHER)
        .collect();
    let [role] = publishers.as_slice() else {
        return Err(format!("there has to be exactly one {PUBLISHER}"));
    };
    let only_catalog = matches!(&role.paths, PathSet::Paths(paths)
        if paths.iter().map(PathPattern::value).eq([CATALOG_FILE]));
    if !only_catalog {
        return Err(format!("{PUBLISHER} may sign more than the catalog"));
    }
    if !repository.root().signed.consistent_snapshot {
        return Err("the root does not ask for consistent snapshots".into());
    }
    let name = TargetName::new(CATALOG_FILE).map_err(|e| e.to_string())?;
    if targets.targets_iter().filter(|(n, _)| **n == name).count() != 1 {
        return Err("the catalog is not signed by exactly one role".into());
    }
    let entry = role
        .targets
        .as_ref()
        .and_then(|t| t.signed.targets.get(&name))
        .ok_or(format!("{PUBLISHER} does not sign the catalog"))?;
    let issued = entry.custom.get("issued").and_then(|v| v.as_str());
    let issued: jiff::Timestamp = issued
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
    if bytes != catalog {
        return Err("the signed catalog is not the generated one".into());
    }
    if issued >= repository.timestamp().signed.expires {
        return Err("the catalog was issued after it expires".into());
    }
    Ok(())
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
