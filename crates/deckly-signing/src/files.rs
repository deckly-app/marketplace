//! Bounded reading, and writing that never replaces anything.

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

/// The largest signed document that clients accept.
pub const MAX_DOCUMENT_BYTES: u64 = 64 * 1024;

/// A regular file of at most `max` bytes, or `None` when there is nothing.
/// Any other error could hide a file, so it is one.
pub fn read(path: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(&e)),
        Ok(kind) if !kind.is_file() => return Err(fail(&"is not a regular file")),
        Ok(_) => {}
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(max.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(|e| fail(&e))?;
    if bytes.len() as u64 > max {
        return Err(fail(&format!("is larger than {max} bytes")));
    }
    Ok(Some(bytes))
}

pub fn required(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    read(path, max)?.ok_or_else(|| format!("{}: not found", path.display()))
}

/// The names in a folder; none if it does not exist.
pub fn names(dir: &Path) -> Result<Vec<String>, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(fail)?,
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = entry.map_err(fail)?.file_name();
        let name = name.into_string();
        names.push(name.map_err(|_| format!("{}: a name is not text", dir.display()))?);
    }
    Ok(names)
}

/// Writes new files, all or none: what was written before an error is
/// removed again.
pub fn create_all(files: &[(std::path::PathBuf, Vec<u8>)]) -> Result<(), String> {
    for (n, (path, bytes)) in files.iter().enumerate() {
        let mut created = false;
        let result = File::options()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| {
                created = true;
                file.write_all(bytes)?;
                file.sync_all()
            });
        if let Err(e) = result {
            for (path, _) in files.iter().take(n + usize::from(created)) {
                let _ = fs::remove_file(path);
            }
            return Err(format!("{}: {e}", path.display()));
        }
    }
    Ok(())
}
