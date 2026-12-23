//! Writing a generated catalog.

use crate::{Snapshot, image};
use std::fs;
use std::path::{Path, PathBuf};

/// Writes the snapshot to the new folder `out`. The files are written to a
/// folder next to it that is renamed at the end, so `out` is complete or
/// does not exist.
pub fn write(snapshot: &Snapshot, out: &Path) -> Result<(), String> {
    if fs::symlink_metadata(out).is_ok() {
        return Err(format!("{} already exists", out.display()));
    }
    let fail = |e: std::io::Error| format!("{}: {e}", out.display());
    let staging = staging(out).ok_or_else(|| format!("{} has no name", out.display()))?;
    // Fails when it exists, so only our own folder is ever removed.
    fs::create_dir(&staging).map_err(fail)?;
    let result = fill(snapshot, &staging).and_then(|()| fs::rename(&staging, out).map_err(fail));
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn staging(out: &Path) -> Option<PathBuf> {
    let mut name = std::ffi::OsString::from(".");
    name.push(out.file_name()?);
    name.push(format!(".{}.partial", std::process::id()));
    Some(out.with_file_name(name))
}

fn fill(snapshot: &Snapshot, dir: &Path) -> Result<(), String> {
    let save = |name: &str, bytes: &[u8]| {
        fs::write(dir.join(name), bytes).map_err(|e| format!("{name}: {e}"))
    };
    for name in ["details", "media"] {
        fs::create_dir(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
    }
    for (name, bytes) in &snapshot.documents {
        save(name, bytes)?;
    }
    for (name, (media, image)) in &snapshot.images {
        // Checked again: the file may have changed since it was read.
        save(name, &image::read(media, image)?)?;
    }
    Ok(())
}
