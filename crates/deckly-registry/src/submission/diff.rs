//! What a submission changes in the registry, file by file.

use crate::read;
use deckly_catalog::limits::MAX_BANNER_BYTES;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

/// Files and folders looked at.
const MAX_ENTRIES: usize = 500_000;
const MAX_DEPTH: usize = 32;
/// More than one release with its images can need.
pub const MAX_CHANGES: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub path: String,
    /// The new content; none when the file is gone or is not a file.
    pub sha256: Option<String>,
}

/// The files of `submitted` that are not the same in `registry`, sorted.
/// Links are never followed.
pub fn changes(registry: &Path, submitted: &Path) -> Result<Vec<Change>, String> {
    let mut walk = Walk {
        entries: 0,
        changes: Vec::new(),
    };
    walk.folder(Some(registry), Some(submitted), "", 0)?;
    walk.changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(walk.changes)
}

struct Walk {
    entries: usize,
    changes: Vec<Change>,
}

fn names(dir: Option<&Path>) -> Result<BTreeSet<OsString>, String> {
    let Some(dir) = dir else {
        return Ok(BTreeSet::new());
    };
    let entries = read::entries(dir, MAX_ENTRIES).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(entries
        .iter()
        .filter_map(|path| path.file_name().map(Into::into))
        .collect())
}

impl Walk {
    fn folder(
        &mut self,
        old: Option<&Path>,
        new: Option<&Path>,
        prefix: &str,
        depth: usize,
    ) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("its folders are nested too deep".into());
        }
        let mut old_names = names(old)?;
        let mut new_names = names(new)?;
        if depth == 0 {
            // Neither is part of the registry: git's own data, and what
            // building this tool leaves in the trusted checkout.
            old_names.remove(&OsString::from(".git"));
            new_names.remove(&OsString::from(".git"));
            if !new_names.contains(&OsString::from("target")) {
                old_names.remove(&OsString::from("target"));
            }
        }
        for name in old_names.union(&new_names) {
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                return Err(format!("it has more than {MAX_ENTRIES} files"));
            }
            let path = format!("{prefix}{}", name.to_string_lossy());
            let side = |dir: Option<&Path>| dir.map(|d| d.join(name));
            let old = side(old.filter(|_| old_names.contains(name)));
            let new = side(new.filter(|_| new_names.contains(name)));
            self.entry(old.as_deref(), new.as_deref(), &path, depth)?;
        }
        Ok(())
    }

    fn entry(
        &mut self,
        old: Option<&Path>,
        new: Option<&Path>,
        path: &str,
        depth: usize,
    ) -> Result<(), String> {
        let kind = |p: Option<&Path>| {
            p.map(|p| fs::symlink_metadata(p).map_err(|e| format!("{path:.200}: {e}")))
                .transpose()
        };
        let (old_kind, new_kind) = (kind(old)?, kind(new)?);
        let is_dir = |m: &Option<fs::Metadata>| m.as_ref().is_some_and(|m| m.is_dir());
        let is_file = |m: &Option<fs::Metadata>| m.as_ref().is_some_and(|m| m.is_file());
        let (old_dir, new_dir) = (is_dir(&old_kind), is_dir(&new_kind));
        if old_dir || new_dir {
            self.folder(
                old.filter(|_| old_dir),
                new.filter(|_| new_dir),
                &format!("{path}/"),
                depth + 1,
            )?;
            if (old_dir || old.is_none()) && (new_dir || new.is_none()) {
                return Ok(());
            }
        }
        let same = match (old, new) {
            (Some(old), Some(new)) if is_file(&old_kind) && is_file(&new_kind) => {
                same_file(old, new)
            }
            (Some(old), Some(new)) => fs::read_link(old)
                .and_then(|old| Ok(old == fs::read_link(new)?))
                .or(Ok(false)),
            _ => Ok(false),
        };
        if same.map_err(|e| format!("{path:.200}: {e}"))? {
            return Ok(());
        }
        if self.changes.len() == MAX_CHANGES {
            return Err(format!("it changes more than {MAX_CHANGES} files"));
        }
        let sha256 = match new {
            Some(new) if is_file(&new_kind) => Some(deckly_catalog::sha256(
                &read::file(new, MAX_BANNER_BYTES).map_err(|e| format!("{path:.200}: {e}"))?,
            )),
            _ => None,
        };
        self.changes.push(Change {
            path: path.to_owned(),
            sha256,
        });
        Ok(())
    }
}

fn same_file(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (a, b) = (File::open(a)?, File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let mut b = BufReader::new(b).bytes();
    for byte in BufReader::new(a).bytes() {
        if b.next().transpose()? != Some(byte?) {
            return Ok(false);
        }
    }
    Ok(b.next().is_none())
}
