//! Bounded reading of registry files. Check each folder before its children.

use serde::de::DeserializeOwned;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub fn folder(dir: &Path) -> Result<(), String> {
    // A trailing slash on the registry argument would dereference a link.
    let dir = dir.components().as_path();
    let kind = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if !kind.is_dir() {
        return Err("is not a folder".into());
    }
    Ok(())
}

/// The entries of a real folder, sorted by name.
pub fn entries(dir: &Path, max: usize) -> Result<Vec<PathBuf>, String> {
    folder(dir)?;
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        if paths.len() == max {
            return Err(format!("has more than {max} entries"));
        }
        paths.push(entry.map_err(|e| e.to_string())?.path());
    }
    paths.sort();
    Ok(paths)
}

/// A regular file of at most `max` bytes.
pub fn file(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let kind = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !kind.is_file() {
        return Err("is not a regular file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(max.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err(format!("is larger than {max} bytes"));
    }
    Ok(bytes)
}

/// The largest record.
const MAX_RECORD_BYTES: u64 = 256 * 1024;

pub fn json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let bytes = file(path, MAX_RECORD_BYTES)?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
