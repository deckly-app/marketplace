//! The accepted snapshot on disk: one file that is replaced as a whole.
//!
//! It has the signed files as they came. Nothing in it is trusted when it is
//! read: they are verified again, starting from the pinned root.

use crate::verify::{Files, MAX_METADATA_BYTES, MAX_ROOT_UPDATES};
use deckly_catalog::limits::MAX_CATALOG_BYTES;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

const FILE: &str = "accepted.json";
const PARTIAL: &str = "accepted.json.partial";
const LOCK: &str = "refresh.lock";
const FORMAT: u32 = 1;
/// The largest catalog and documents. JSON text at most doubles in a string:
/// only its quotes, backslashes and line breaks are escaped.
const MAX_BYTES: u64 =
    2 * (MAX_CATALOG_BYTES + (MAX_ROOT_UPDATES + 4) * MAX_METADATA_BYTES) + 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct State {
    format: u32,
    checked: u64,
    files: BTreeMap<String, String>,
}

/// The accepted snapshot.
pub struct Accepted {
    /// When it was last checked with its host, in seconds since 1970.
    pub checked: u64,
    pub files: Files,
}

/// Keeps other refreshes out while the returned file is open.
pub fn lock(dir: &Path) -> Result<File, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
    fs::create_dir_all(dir).map_err(fail)?;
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

/// The accepted snapshot, or none before the first one.
pub fn read(dir: &Path) -> Result<Option<Accepted>, String> {
    let fail = |e: String| format!("the saved catalog cannot be read: {e}");
    let file = match File::open(dir.join(FILE)) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(e.to_string())),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| fail(e.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(fail("it is too large".into()));
    }
    let state: State = serde_json::from_slice(&bytes).map_err(|e| fail(e.to_string()))?;
    if state.format != FORMAT {
        return Err(fail(format!("format {} is not supported", state.format)));
    }
    let files = state.files.into_iter();
    Ok(Some(Accepted {
        checked: state.checked,
        files: files.map(|(k, v)| (k, v.into_bytes())).collect(),
    }))
}

/// Replaces the accepted snapshot, or leaves it as it was. Only when the very
/// last step fails is the new one in place despite the error.
pub fn write(dir: &Path, accepted: Accepted) -> Result<(), String> {
    let fail = |e: String| format!("the catalog cannot be saved: {e}");
    let files = accepted
        .files
        .into_iter()
        .map(|(path, bytes)| Ok((path, String::from_utf8(bytes)?)))
        .collect::<Result<_, std::string::FromUtf8Error>>()
        .map_err(|e| fail(e.to_string()))?;
    let state = State {
        format: FORMAT,
        checked: accepted.checked,
        files,
    };
    let bytes = serde_json::to_vec(&state).map_err(|e| fail(e.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(fail("it is too large".into()));
    }
    let partial = dir.join(PARTIAL);
    let result = File::create(&partial)
        .and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&partial, dir.join(FILE)))
        .and_then(|()| sync(dir));
    result.map_err(|e| {
        let _ = fs::remove_file(&partial);
        fail(e.to_string())
    })
}

/// Makes the new name last through a power failure.
fn sync(dir: &Path) -> std::io::Result<()> {
    // Windows cannot open a folder as a file; NTFS journals the rename.
    if cfg!(unix) {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}
