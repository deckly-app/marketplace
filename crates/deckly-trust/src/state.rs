//! Files in the store's folder. Each one is replaced as a whole.

use crate::verify::{MAX_DOCUMENTS, MAX_METADATA_BYTES, MAX_ROOTS};
use deckly_catalog::limits::{MAX_CATALOG_BYTES, MAX_REVOCATIONS_BYTES};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;

const LOCK: &str = "refresh.lock";
const FORMAT: u32 = 1;
/// The largest catalog, revocations and documents. JSON text at most doubles in a string:
/// only its quotes, backslashes and line breaks are escaped.
const MAX_BYTES: u64 = 2
    * (MAX_CATALOG_BYTES
        + MAX_REVOCATIONS_BYTES
        + (MAX_ROOTS + MAX_DOCUMENTS) as u64 * MAX_METADATA_BYTES)
    + 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    format: u32,
    content: T,
}

/// Keeps other refreshes out while the returned file is open.
pub fn lock(dir: &Path) -> Result<File, String> {
    let fail = |e: io::Error| format!("{}: {e}", dir.display());
    if !dir.is_dir() {
        fs::create_dir_all(dir).map_err(fail)?;
        // Without this folder everything starts anew, so make it last too.
        // Not every parent can be opened, and the refresh works without.
        if let Some(parent) = dir.parent().filter(|_| cfg!(unix)) {
            let _ = File::open(parent).and_then(|parent| parent.sync_all());
        }
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))
        .map_err(fail)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err("another refresh is running".into()),
        Err(TryLockError::Error(e)) => Err(fail(e)),
    }
}

/// The content of a file, or none if there is no such file. `what` is its
/// name in messages.
pub fn read<T: DeserializeOwned>(dir: &Path, file: &str, what: &str) -> Result<Option<T>, String> {
    let fail = |e: String| format!("{what} cannot be read: {e}");
    let file = match File::open(dir.join(file)) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(e.to_string())),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| fail(e.to_string()))?;
    decode(what, &bytes).map(Some)
}

pub fn decode<T: DeserializeOwned>(what: &str, bytes: &[u8]) -> Result<T, String> {
    let fail = |e: String| format!("{what} cannot be read: {e}");
    if bytes.len() as u64 > MAX_BYTES {
        return Err(fail("it is too large".into()));
    }
    let envelope: Envelope<T> = serde_json::from_slice(bytes).map_err(|e| fail(e.to_string()))?;
    if envelope.format != FORMAT {
        return Err(fail(format!("format {} is not supported", envelope.format)));
    }
    Ok(envelope.content)
}

pub fn encode(what: &str, content: &impl Serialize) -> Result<Vec<u8>, String> {
    let fail = |e: String| format!("{what} cannot be saved: {e}");
    let envelope = Envelope {
        format: FORMAT,
        content,
    };
    let bytes = serde_json::to_vec(&envelope).map_err(|e| fail(e.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(fail("it is too large".into()));
    }
    Ok(bytes)
}

/// Replaces a file. After an error it is as it was.
pub fn write(dir: &Path, file: &str, what: &str, bytes: &[u8]) -> Result<(), String> {
    let partial = dir.join(format!("{file}.partial"));
    let result = File::create(&partial)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&partial, dir.join(file)));
    result.map_err(|e| {
        let _ = fs::remove_file(&partial);
        format!("{what} cannot be saved: {e}")
    })
}

/// Makes the last [`write`] last through a power failure.
pub fn sync(dir: &Path, file: &str) -> io::Result<()> {
    if cfg!(windows) {
        // Windows has no documented way to flush a rename. This is the most
        // that it offers without unsafe code: flush the file by its new name.
        File::options().write(true).open(dir.join(file))?.sync_all()
    } else {
        File::open(dir)?.sync_all()
    }
}
