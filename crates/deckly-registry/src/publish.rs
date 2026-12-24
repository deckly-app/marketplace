//! Putting a generated catalog and its signed documents on a host.
//!
//! The host is a folder that is served as the catalog's base address. Files
//! are added in the order of `docs/signed-snapshots.md`, the timestamp last,
//! and each one is renamed into place when it is complete. Until the
//! timestamp is replaced, readers see the generation before, and the files
//! that it needs are never changed or removed. See `docs/publishing.md`.

use crate::{clients, read};
use deckly_catalog::limits::{MAX_CATALOG_BYTES, MAX_REVOCATIONS_BYTES};
use deckly_catalog::{CATALOG_FILE, Catalog, Details, REVOCATIONS_FILE, Revocations, sha256};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The largest signed document that a client accepts.
pub const MAX_DOCUMENT_BYTES: u64 = 64 * 1024;
/// The most roots a client follows: the pinned one and 256 after it.
const MAX_ROOTS: u64 = 257;
/// Files in the generated `details` or `media` folder.
const MAX_ASSETS: usize = 1_000_000;

pub(crate) const TRUST: &str = "trust/";
pub(crate) const TIMESTAMP: &str = "trust/timestamp.json";
pub(crate) const PUBLISHER: &str = "catalog-publisher";
/// The files that are signed under their hash, each by the only role for it.
pub(crate) const SIGNED: [(&str, &str); 2] =
    [(PUBLISHER, CATALOG_FILE), ("revocations", REVOCATIONS_FILE)];

/// What to do about a host that lost files.
pub(crate) const PUBLISH_AGAIN: &str = "If the host lost some of its files, \
     publish the current publication again first";

/// Files by their path relative to the catalog's base address.
pub type Files = BTreeMap<String, Vec<u8>>;

/// One file to put on the host, by its path relative to the base address.
pub struct Upload {
    pub path: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Upload {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} ({} bytes)", self.path, self.bytes.len())
    }
}

/// What one publication adds to a host, in the order that keeps the host
/// readable after each step. Files that the host already has are left out.
#[derive(Debug)]
pub struct Publication {
    site: PathBuf,
    uploads: Vec<Upload>,
    /// The host's timestamp when it was checked.
    timestamp: Option<Vec<u8>>,
    /// Keeps other publications to this host out until this one ends.
    _lock: Lock,
}

impl Publication {
    /// Checks the output of `deckly-registry generate` in `generated` and the
    /// documents that sign it against each other and against what the host
    /// in `site` has published. `signed` has the files by their paths:
    /// `<sha256>.catalog.json`, `<sha256>.revocations.json` and `trust/…`.
    /// Nothing is written.
    pub fn prepare(generated: &Path, signed: &Files, site: &Path) -> Result<Self, Vec<String>> {
        let lock = lock(site).map_err(|e| vec![e])?;
        let (contents, assets) = generated_files(generated)?;
        let documents = Documents::check(signed, &contents)?;
        let published = Published::read(site, signed).map_err(|e| vec![e])?;

        let current = published.timestamp.as_ref();
        let same = current.is_some_and(|old| signed.get(TIMESTAMP) == Some(&old.bytes));
        let mut problems = documents.follow(current, same);
        let mut uploads = Vec::new();
        if documents.roots < MAX_ROOTS {
            let next = format!("{TRUST}{}.root.json", documents.roots + 1);
            match published.exists(&next) {
                Ok(false) => {}
                Ok(true) => problems.push(format!(
                    "the host has {next}, which this publication does not have"
                )),
                Err(e) => problems.push(format!("{next} on the host: {e}")),
            }
        }
        let files = assets.into_iter().chain(
            signed
                .iter()
                .map(|(path, bytes)| (path.clone(), bytes.clone())),
        );
        for (path, bytes) in files {
            if path == TIMESTAMP {
                if published
                    .timestamp
                    .as_ref()
                    .is_none_or(|t| t.bytes != bytes)
                {
                    uploads.push(Upload { path, bytes });
                }
                continue;
            }
            match published.file(&path, bytes.len() as u64) {
                Ok(None) => uploads.push(Upload { path, bytes }),
                Ok(Some(old)) if old == bytes => {}
                Ok(Some(_)) => problems.push(match generation_of(&path) {
                    Some(n) => format!(
                        "generation {n} was already published with other content; \
                         use a new generation"
                    ),
                    None => format!(
                        "{path}: the host has other content; a published file never changes"
                    ),
                }),
                Err(e) => problems.push(format!("{path} on the host: {e}")),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let planned: Files = uploads
            .iter()
            .map(|u| (u.path.clone(), u.bytes.clone()))
            .collect();
        clients::check(site, &planned, current.is_some(), &contents).map_err(|e| vec![e])?;
        uploads.sort_by_cached_key(|upload| order(&upload.path));
        Ok(Self {
            site: site.to_path_buf(),
            uploads,
            timestamp: published.timestamp.map(|t| t.bytes),
            _lock: lock,
        })
    }

    pub fn uploads(&self) -> &[Upload] {
        &self.uploads
    }

    /// Uploads everything, in order. After an error, running the same
    /// publication again goes on where it stopped.
    pub fn finish(self) -> Result<(), String> {
        let steps = self.uploads.len();
        self.stop_after(steps)
    }

    /// Uploads the first `steps` files and stops, as a run that is cut off.
    pub fn stop_after(self, steps: usize) -> Result<(), String> {
        let uploads = self.uploads.get(..steps).ok_or("not that many uploads")?;
        let seen = self.timestamp.as_deref();
        if !uploads.is_empty() {
            remove_partial_files(&self.site)?;
        }
        uploads.iter().try_for_each(|u| upload(&self.site, u, seen))
    }
}

/// Removes what a run that was killed left behind. Nothing refers to it,
/// and no other run is writing: this one holds the lock.
fn remove_partial_files(site: &Path) -> Result<(), String> {
    for (folder, name) in [
        ("", "the site folder"),
        ("trust", "trust/"),
        ("details", "details/"),
        ("media", "media/"),
    ] {
        // Without a slash at the end, which would follow a link.
        let dir = site.join(folder);
        if metadata(&dir)?.is_none() {
            continue;
        }
        read::folder(&dir).map_err(|e| format!("{name} on the host: {e}"))?;
        let fail = |e: std::io::Error| format!("{name} on the host: {e}");
        for entry in fs::read_dir(&dir).map_err(fail)? {
            let entry = entry.map_err(fail)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') && name.ends_with(".partial") {
                fs::remove_file(entry.path()).map_err(fail)?;
            }
        }
    }
    Ok(())
}

/// Puts one file on the host: written next to its place and renamed, so a
/// reader sees the whole file or the one before. Only the timestamp is ever
/// replaced; other files may only be written again with the same bytes.
fn upload(site: &Path, upload: &Upload, seen: Option<&[u8]>) -> Result<(), String> {
    let path = &upload.path;
    let fail = |e: std::io::Error| format!("{path}: {e}");
    let target = local(site, path).ok_or_else(|| format!("{path}: not a plain relative path"))?;
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(format!("{path}: not a plain relative path"));
    };
    // Never through a link: it could lead out of the site.
    let folder = |dir: &Path, create: fn(&Path) -> std::io::Result<()>| {
        if metadata(dir)?.is_none() {
            create(dir).map_err(|e| e.to_string())?;
        }
        read::folder(dir)
    };
    folder(site, |dir| fs::create_dir_all(dir)).map_err(|e| format!("{}: {e}", site.display()))?;
    if dir != site {
        folder(dir, |dir| fs::create_dir(dir)).map_err(|e| format!("{path}: {e}"))?;
    }
    let old = (path != TIMESTAMP)
        .then(|| host_file(&target, upload.bytes.len() as u64))
        .transpose()
        .map_err(|e| format!("{path} on the host: {e}"))?
        .flatten();
    if let Some(old) = old {
        if old != upload.bytes {
            return Err(format!(
                "{path}: the host has other content; a published file never changes"
            ));
        }
        return Ok(());
    }
    if path == TIMESTAMP {
        // Something else may have published since the checks.
        let now = host_file(&target, MAX_DOCUMENT_BYTES)
            .map_err(|e| format!("{path} on the host: {e}"))?;
        if now.as_deref() != seen && now.as_ref() != Some(&upload.bytes) {
            return Err(format!(
                "{path} changed on the host since the checks; it was not replaced"
            ));
        }
    }
    let mut partial = std::ffi::OsString::from(".");
    partial.push(name);
    partial.push(format!(".{}.partial", std::process::id()));
    let partial = dir.join(partial);
    // Never through a link that was left at its place.
    if metadata(&partial)?.is_some() {
        fs::remove_file(&partial).map_err(fail)?;
    }
    let written = File::options()
        .write(true)
        .create_new(true)
        .open(&partial)
        .and_then(|mut file| {
            file.write_all(&upload.bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&partial, &target));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written.map_err(fail)?;
    // Each rename lasts through a power failure before the next file, so
    // the timestamp never survives without what it leads to.
    sync(dir, &target)
        .and_then(|()| if dir == site { Ok(()) } else { sync(site, dir) })
        .map_err(|e| format!("{path}: in place, but not flushed: {e}"))
}

/// Flushes the entry `name` of the folder `dir`.
fn sync(dir: &Path, name: &Path) -> std::io::Result<()> {
    if cfg!(windows) {
        // Windows has no documented way to flush a rename or a folder.
        // This is the most that it offers without unsafe code.
        if name.is_file() {
            File::options().write(true).open(name)?.sync_all()?;
        }
        Ok(())
    } else {
        File::open(dir)?.sync_all()
    }
}

/// Ends when it is dropped. Closing the file alone would not do: a process
/// that was being started at that moment may still have it open.
#[derive(Debug)]
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // If this fails, closing the file still ends the lock.
        let _ = self.0.unlock();
    }
}

/// Keeps other publications to `site` out until the result is dropped.
/// The lock file is next to the site, so that it is not published.
fn lock(site: &Path) -> Result<Lock, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", site.display());
    // `.` and `..` have no name of their own.
    let site = match site.file_name() {
        Some(_) => site.to_path_buf(),
        None => fs::canonicalize(site).map_err(fail)?,
    };
    let name = site
        .file_name()
        .ok_or_else(|| format!("{} has no name", site.display()))?;
    if let Some(parent) = site.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    let mut lock = std::ffi::OsString::from(".");
    lock.push(name);
    lock.push(".publish.lock");
    let path = site.with_file_name(lock);
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(fail)?;
    match file.try_lock() {
        Ok(()) => Ok(Lock(file)),
        Err(fs::TryLockError::WouldBlock) => Err(format!(
            "another publication to {} is running",
            site.display()
        )),
        Err(fs::TryLockError::Error(e)) => Err(fail(e)),
    }
}

/// The signed files of a publication from a folder, by their relative paths.
pub fn read_signed(dir: &Path) -> Result<Files, String> {
    let fail = |path: &Path, e: String| format!("{}: {e}", path.display());
    let mut files = BTreeMap::new();
    for path in read::entries(dir, 4).map_err(|e| fail(dir, e))? {
        let name = file_name(&path).ok_or_else(|| fail(&path, "not a plain name".into()))?;
        if name == "trust" {
            let max = MAX_ROOTS as usize + 32;
            for path in read::entries(&path, max).map_err(|e| fail(&path, e))? {
                let name =
                    file_name(&path).ok_or_else(|| fail(&path, "not a plain name".into()))?;
                let bytes = read::file(&path, MAX_DOCUMENT_BYTES).map_err(|e| fail(&path, e))?;
                files.insert(format!("{TRUST}{name}"), bytes);
            }
        } else {
            let bytes = read::file(&path, MAX_CATALOG_BYTES).map_err(|e| fail(&path, e))?;
            files.insert(name, bytes);
        }
    }
    Ok(files)
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name()?.to_str().map(str::to_string)
}

/// The generated catalog and revocations, in the order of [`SIGNED`].
pub(crate) type Contents = [Vec<u8>; 2];

/// The generated catalog and revocations, and every details document and image
/// that the catalog needs, each checked against it. The folder has nothing
/// else.
fn generated_files(dir: &Path) -> Result<(Contents, Files), Vec<String>> {
    let fail = |path: &str, e: String| vec![format!("{path} in {}: {e}", dir.display())];
    read::folder(dir).map_err(|e| fail(".", e))?;
    let bytes = read::file(&dir.join(CATALOG_FILE), MAX_CATALOG_BYTES)
        .map_err(|e| fail(CATALOG_FILE, e))?;
    let catalog = Catalog::parse(&bytes).map_err(|e| fail(CATALOG_FILE, e))?;

    let revoked = read::file(&dir.join(REVOCATIONS_FILE), MAX_REVOCATIONS_BYTES)
        .map_err(|e| fail(REVOCATIONS_FILE, e))?;
    let revocations = Revocations::parse(&revoked).map_err(|e| fail(REVOCATIONS_FILE, e))?;

    let mut assets = Assets {
        dir,
        files: BTreeMap::new(),
        problems: Vec::new(),
    };
    for listing in catalog.all() {
        for release in &listing.releases {
            let mut packages = release.packages.iter();
            if packages.any(|p| revocations.of(&p.sha256).is_some()) {
                let problem = format!("{} {} is revoked", listing.id, release.version);
                assets.problems.push(problem);
            }
            let icon = &release.icon;
            assets.approved(icon.path(), icon.bytes, &icon.sha256);
            let asset = &release.details;
            let path = asset.details_path();
            let Some(bytes) = assets.approved(path.clone(), asset.bytes, &asset.sha256) else {
                continue;
            };
            let details = match serde_json::from_slice::<Details>(&bytes) {
                Ok(details) => details,
                Err(e) => {
                    let problem = format!("{path} is not valid: {:.200}", e.to_string());
                    assets.problems.push(problem);
                    continue;
                }
            };
            if details.id != listing.id || details.version != release.version {
                let problem = format!("{path} belongs to another release");
                assets.problems.push(problem);
            }
            // What clients refuse to show, and the limits for its images.
            let limits = details.problems();
            if !limits.is_empty() {
                let found = limits.into_iter().map(|p| format!("{path}: {p}"));
                assets.problems.extend(found);
                continue;
            }
            for image in details.screenshots.iter().chain(&details.banner) {
                assets.approved(image.path(), image.bytes, &image.sha256);
            }
        }
    }
    let Assets {
        files: assets,
        mut problems,
        ..
    } = assets;

    for path in read::entries(dir, 4).map_err(|e| fail(".", e))? {
        let name = file_name(&path).unwrap_or_default();
        match name.as_str() {
            CATALOG_FILE | REVOCATIONS_FILE => {}
            "details" | "media" => {
                for file in read::entries(&path, MAX_ASSETS).map_err(|e| fail(&name, e))? {
                    let relative = format!("{name}/{}", file_name(&file).unwrap_or_default());
                    if !assets.contains_key(&relative) {
                        problems.push(format!("{relative}: is not part of the catalog"));
                    }
                }
            }
            _ => problems.push(format!("{name}: is not part of the catalog")),
        }
    }
    if problems.is_empty() {
        Ok(([bytes, revoked], assets))
    } else {
        Err(problems)
    }
}

/// The files of a generated catalog that were checked so far.
struct Assets<'a> {
    dir: &'a Path,
    files: Files,
    problems: Vec<String>,
}

impl Assets<'_> {
    /// The file at `path` if it is the approved one; else a problem.
    fn approved(&mut self, path: String, size: u64, hash: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.files.get(&path) {
            return Some(bytes.clone());
        }
        let result = read::file(&self.dir.join(&path), size).and_then(|bytes| {
            if bytes.len() as u64 == size && sha256(&bytes) == hash {
                Ok(bytes)
            } else {
                Err("is not the approved file".into())
            }
        });
        match result {
            Ok(bytes) => {
                self.files.insert(path, bytes.clone());
                Some(bytes)
            }
            Err(e) => {
                self.problems.push(format!("{path}: {e}"));
                None
            }
        }
    }
}

/// What the signed documents say, once they were found to belong together.
struct Documents {
    /// The version of the timestamp.
    version: u64,
    snapshot: u64,
    generation: u64,
    roots: u64,
    /// The versions of the documents that the snapshot lists, by role.
    roles: BTreeMap<String, u64>,
}

#[derive(Deserialize)]
struct Signed<T> {
    signed: T,
}

/// A timestamp or snapshot: the documents it lists.
#[derive(Deserialize)]
struct Listing {
    version: u64,
    meta: BTreeMap<String, Meta>,
}

#[derive(Deserialize)]
struct Meta {
    version: u64,
    length: Option<u64>,
    hashes: Option<Hashes>,
}

#[derive(Deserialize)]
struct Hashes {
    sha256: String,
}

/// A targets document: the files it lists.
#[derive(Deserialize)]
struct Targets {
    #[serde(default)]
    targets: BTreeMap<String, Target>,
}

#[derive(Deserialize)]
struct Target {
    length: u64,
    hashes: Hashes,
}

impl Documents {
    /// Follows the timestamp to the snapshot, the snapshot to its documents
    /// and its roles' documents to the catalog and the revocations. Signatures
    /// are not checked here: clients do that, and refuse what does not verify.
    fn check(signed: &Files, contents: &Contents) -> Result<Self, Vec<String>> {
        let mut problems = Vec::new();
        let mut roots = Vec::new();
        for ((_, file), content) in SIGNED.iter().zip(contents) {
            let path = named(file, content);
            match signed.get(&path) {
                None => problems.push(format!("{path}: the signed file is missing")),
                Some(bytes) if bytes != content => {
                    problems.push(format!("{path} does not have the content of its name"));
                }
                Some(_) => {}
            }
        }
        for (path, bytes) in signed {
            match kind(path) {
                Some(Kind::Content(file)) => {
                    let generated = SIGNED
                        .iter()
                        .zip(contents)
                        .any(|((_, name), c)| *name == file && *path == named(name, c));
                    if !generated {
                        problems.push(format!(
                            "{path}: the signed file is not the generated {file}"
                        ));
                    }
                }
                Some(_) if bytes.len() as u64 > MAX_DOCUMENT_BYTES => {
                    problems.push(format!("{path}: larger than {MAX_DOCUMENT_BYTES} bytes"));
                }
                Some(Kind::Document(n, role)) if role == "root" => roots.push(n),
                Some(_) => {}
                None => problems.push(format!(
                    "{path}: is not a signed document, catalog or list of revocations"
                )),
            }
        }
        roots.sort_unstable();
        let count = roots.len() as u64;
        if count == 0 || count > MAX_ROOTS || roots.iter().zip(1..).any(|(n, i)| *n != i) {
            problems.push(format!("the roots are not numbered 1 to {count}"));
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        check_roots(signed, count)?;

        let mut listed = vec![TIMESTAMP.to_string()];
        let mut roles = BTreeMap::new();
        let found = (|| -> Result<(u64, u64, u64), String> {
            let timestamp: Listing = document(signed, TIMESTAMP)?;
            let meta = timestamp
                .meta
                .get("snapshot.json")
                .ok_or("trust/timestamp.json does not list the snapshot")?;
            let path = format!("{TRUST}{}.snapshot.json", meta.version);
            let snapshot: Listing = listed_document(signed, &path, meta, TIMESTAMP)?;
            listed.push(path.clone());
            let mut generation = None;
            for (name, meta) in &snapshot.meta {
                let role = name
                    .strip_suffix(".json")
                    .filter(|role| valid_role(role))
                    .ok_or_else(|| format!("{path} lists {name:.64}"))?;
                let document = format!("{TRUST}{}.{role}.json", meta.version);
                let targets: Targets = listed_document(signed, &document, meta, &path)?;
                roles.insert(role.to_string(), meta.version);
                if role == PUBLISHER {
                    generation = Some(meta.version);
                }
                for ((signer, file), content) in SIGNED.iter().zip(contents) {
                    let entry = targets
                        .targets
                        .get(*file)
                        .filter(|t| t.length == content.len() as u64)
                        .filter(|t| t.hashes.sha256 == sha256(content));
                    if role == *signer && entry.is_none() {
                        return Err(format!("{document} does not sign the generated {file}"));
                    }
                }
                listed.push(document);
            }
            let generation =
                generation.ok_or_else(|| format!("{path} does not list {PUBLISHER}.json"))?;
            Ok((timestamp.version, snapshot.version, generation))
        })();
        let (version, snapshot, generation) = found.map_err(|e| vec![e])?;
        for path in signed.keys() {
            let unlisted = matches!(kind(path), Some(Kind::Document(_, role)) if role != "root");
            if unlisted && !listed.contains(path) {
                problems.push(format!("{path}: is not listed by the snapshot"));
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Self {
            version,
            snapshot,
            generation,
            roots: count,
            roles,
        })
    }

    /// What clients refuse after the publication on the host, and at any
    /// time, without looking at keys.
    fn follow(&self, host: Option<&Current>, same_timestamp: bool) -> Vec<String> {
        let mut problems = Vec::new();
        let Some(old) = host else {
            return problems;
        };
        if self.generation < old.generation {
            problems.push(format!(
                "generation {} is lower than the published generation {}",
                self.generation, old.generation
            ));
        }
        if !same_timestamp && self.version <= old.version {
            problems.push(format!(
                "the host has timestamp version {}; a new publication needs a higher version",
                old.version
            ));
        }
        if self.snapshot < old.snapshot {
            problems.push(format!(
                "snapshot version {} is lower than the published snapshot version {}",
                self.snapshot, old.snapshot
            ));
        }
        for (role, version) in &old.roles {
            match self.roles.get(role) {
                None => problems.push(format!(
                    "the snapshot drops {role:.64}, which the host's snapshot lists; clients refuse that"
                )),
                Some(new) if new < version => problems.push(format!(
                    "{role:.64} version {new} is lower than the published version {version}"
                )),
                Some(_) => {}
            }
        }
        problems
    }
}

/// What a root says about itself. Clients ask for the next root before
/// anything else, so a wrong one would stop them all; its signatures are
/// checked with the rest of the publication.
#[derive(Deserialize)]
struct RootFields {
    #[serde(rename = "_type")]
    kind: String,
    version: u64,
    #[serde(rename = "x-deckly-environment")]
    environment: Option<String>,
}

/// Each root is a root, has the version of its name and is for the same
/// clients as the first one. More rules for roots are in `clients`.
fn check_roots(signed: &Files, count: u64) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    let mut first = None;
    for n in 1..=count {
        let path = format!("{TRUST}{n}.root.json");
        let root: RootFields = match document(signed, &path) {
            Ok(root) => root,
            Err(e) => {
                problems.push(e);
                continue;
            }
        };
        if root.kind != "root" {
            problems.push(format!("{path} is not a root"));
        }
        if root.version != n {
            problems.push(format!("{path} is version {}", root.version));
        }
        let environment = root.environment.unwrap_or_default();
        match &first {
            None => first = Some(environment),
            Some(first) if *first != environment => problems.push(format!(
                "{path} is for {environment:.32}, but {TRUST}1.root.json for {first:.32}"
            )),
            Some(_) => {}
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn document<T: DeserializeOwned>(signed: &Files, path: &str) -> Result<T, String> {
    let bytes = signed
        .get(path)
        .ok_or_else(|| format!("{path} is missing"))?;
    parse(path, bytes)
}

fn parse<T: DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice::<Signed<T>>(bytes)
        .map(|document| document.signed)
        .map_err(|e| format!("{path} is not valid: {:.200}", e.to_string()))
}

/// A document as `parent` lists it: by version, length and hash.
fn listed_document<T: DeserializeOwned>(
    signed: &Files,
    path: &str,
    meta: &Meta,
    parent: &str,
) -> Result<T, String> {
    let bytes = signed
        .get(path)
        .ok_or_else(|| format!("{path} is missing, but {parent} lists it"))?;
    let hash = meta
        .hashes
        .as_ref()
        .ok_or_else(|| format!("{parent} lists {path} without its hash"))?;
    if hash.sha256 != sha256(bytes) || meta.length.is_some_and(|l| l != bytes.len() as u64) {
        return Err(format!("{path} is not the one that {parent} lists"));
    }
    #[derive(Deserialize)]
    struct Version {
        version: u64,
    }
    let version: Version = parse(path, bytes)?;
    if version.version != meta.version {
        return Err(format!("{path} is not version {}", meta.version));
    }
    parse(path, bytes)
}

/// What the host has published so far.
struct Published {
    site: PathBuf,
    timestamp: Option<Current>,
}

/// The publication that readers see now.
struct Current {
    bytes: Vec<u8>,
    version: u64,
    snapshot: u64,
    generation: u64,
    roles: BTreeMap<String, u64>,
}

impl Published {
    /// If `signed` is the host's current publication, a snapshot that the
    /// host lost is read from there: publishing it again puts it back.
    fn read(site: &Path, signed: &Files) -> Result<Self, String> {
        let mut published = Self {
            site: site.to_path_buf(),
            timestamp: None,
        };
        if metadata(site)
            .map_err(|e| format!("{}: {e}", site.display()))?
            .is_none()
        {
            return Ok(published);
        }
        read::folder(site).map_err(|e| format!("{}: {e}", site.display()))?;
        // Never through a link: it could lead out of the site.
        for name in ["trust", "details", "media"] {
            let dir = site.join(name);
            if metadata(&dir)?.is_some() {
                read::folder(&dir).map_err(|e| format!("{name} on the host: {e}"))?;
            }
        }
        let fail = |e: String| format!("the host's current publication cannot be read: {e}");
        let Some(bytes) = published
            .file(TIMESTAMP, MAX_DOCUMENT_BYTES)
            .map_err(fail)?
        else {
            return Ok(published);
        };
        let timestamp: Listing = parse(TIMESTAMP, &bytes).map_err(fail)?;
        let snapshot = timestamp
            .meta
            .get("snapshot.json")
            .map(|meta| format!("{TRUST}{}.snapshot.json", meta.version))
            .ok_or_else(|| fail("no snapshot".into()))?;
        let missing = || fail(format!("{snapshot} is missing. {PUBLISH_AGAIN}"));
        let snapshot_bytes = published
            .file(&snapshot, MAX_DOCUMENT_BYTES)
            .map_err(fail)?
            .or_else(|| {
                let same = signed.get(TIMESTAMP) == Some(&bytes);
                signed.get(&snapshot).filter(|_| same).cloned()
            })
            .ok_or_else(missing)?;
        let snapshot: Listing = parse(&snapshot, &snapshot_bytes).map_err(fail)?;
        let roles: BTreeMap<_, _> = snapshot
            .meta
            .iter()
            .filter_map(|(name, meta)| {
                Some((name.strip_suffix(".json")?.to_string(), meta.version))
            })
            .collect();
        let generation = *roles
            .get(PUBLISHER)
            .ok_or_else(|| fail(format!("no {PUBLISHER}")))?;
        published.timestamp = Some(Current {
            bytes,
            version: timestamp.version,
            snapshot: snapshot.version,
            generation,
            roles,
        });
        Ok(published)
    }

    fn file(&self, path: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
        host_file(
            &local(&self.site, path).ok_or("not a plain relative path")?,
            max,
        )
    }

    fn exists(&self, path: &str) -> Result<bool, String> {
        let local = local(&self.site, path).ok_or("not a plain relative path")?;
        Ok(metadata(&local)?.is_some())
    }
}

/// A file on the host, if there is one: at most `max` bytes and one more,
/// which is enough to tell a larger file apart.
pub(crate) fn host_file(path: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    let Some(kind) = metadata(path)? else {
        return Ok(None);
    };
    if !kind.is_file() {
        return Err("is not a regular file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(max.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    Ok(Some(bytes))
}

/// What there is at `path`, without following a link. Only "not found"
/// means that there is nothing: any other error could hide a file.
fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// `path` below `site`, if it is made of plain names.
pub(crate) fn local(site: &Path, path: &str) -> Option<PathBuf> {
    let mut local = site.to_path_buf();
    for part in path.split('/') {
        let plain = !part.is_empty()
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
        if !plain {
            return None;
        }
        local.push(part);
    }
    Some(local)
}

enum Kind {
    /// `<sha256>.<file>`, a file of [`SIGNED`].
    Content(&'static str),
    Timestamp,
    /// `trust/<version>.<role>.json`.
    Document(u64, String),
}

/// The path of a file that is signed under its hash.
fn named(file: &str, content: &[u8]) -> String {
    format!("{}.{file}", sha256(content))
}

fn kind(path: &str) -> Option<Kind> {
    if path == TIMESTAMP {
        return Some(Kind::Timestamp);
    }
    if !path.starts_with(TRUST) {
        return SIGNED.iter().find_map(|(_, file)| {
            let hash = path.strip_suffix(file)?.strip_suffix('.')?;
            crate::approval::is_sha256(hash).then_some(Kind::Content(file))
        });
    }
    let (version, role) = path
        .strip_prefix(TRUST)?
        .strip_suffix(".json")?
        .split_once('.')?;
    let plain = !version.starts_with('0') && version.bytes().all(|b| b.is_ascii_digit());
    let version = version.parse().ok().filter(|_| plain)?;
    valid_role(role).then(|| Kind::Document(version, role.to_string()))
}

/// The names of roles in this registry: lowercase words and hyphens.
fn valid_role(role: &str) -> bool {
    (1..=64).contains(&role.len())
        && role
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn generation_of(path: &str) -> Option<u64> {
    match kind(path)? {
        Kind::Document(n, role) if role == PUBLISHER => Some(n),
        _ => None,
    }
}

/// Where a file goes in the upload order: everything a document lists
/// before the document, and the timestamp last. A new root takes effect as
/// soon as it is there, and may no longer trust the keys of the timestamp
/// that is there, so roots come directly before the timestamp.
fn order(path: &str) -> (u8, u64, String) {
    let rank = |rank| (rank, 0, path.to_string());
    match kind(path) {
        _ if path.starts_with("media/") => rank(0),
        _ if path.starts_with("details/") => rank(1),
        Some(Kind::Content(_)) => rank(2),
        Some(Kind::Document(n, role)) => match role.as_str() {
            "targets" => (3, n, String::new()),
            "snapshot" => (5, n, String::new()),
            "root" => (6, n, String::new()),
            _ => (4, n, role),
        },
        Some(Kind::Timestamp) => rank(7),
        None => rank(8),
    }
}
