//! Reads and checks the Marketplace registry and generates its catalog.
//!
//! The registry is a folder of records, one plugin per folder:
//! `plugins/<id>/plugin.json`, `plugins/<id>/releases/<version>.json`,
//! `plugins/<id>/approvals/<version>.json` and `plugins/<id>/media/`. See `docs/registry.md`.

mod approval;
mod clients;
mod identity;
mod image;
pub mod publish;
mod read;
mod record;
pub mod submission;
mod write;

pub use approval::Authorization;
pub use write::write;

use approval::Approval;
use deckly_catalog::limits::{MAX_CATALOG_BYTES, MAX_LISTINGS, MAX_RELEASES, MAX_TARGETS};
use deckly_catalog::{CATALOG_FILE, Catalog, FORMAT, Listing, Publisher};
use identity::Identities;
use record::Review;
use semver::Version;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The targets the registry accepts. The format allows others, so adding
/// one here does not need a new format.
const TARGETS: [&str; 10] = [
    "aarch64-apple-darwin",
    "aarch64-pc-windows-gnullvm",
    "aarch64-pc-windows-msvc",
    "aarch64-unknown-linux-gnu",
    "aarch64-unknown-linux-musl",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-gnu",
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
];

/// Files in one plugin's `media` folder.
const MAX_MEDIA_FILES: usize = 10_000;

const MAX_PROBLEMS: usize = 100;
const MAX_PROBLEM_BYTES: usize = 1024;

/// A checked registry, ready to write as a catalog.
#[derive(Debug, Default)]
pub struct Snapshot {
    /// Plugins in the registry, listed or not.
    pub plugins: usize,
    /// Approved releases.
    pub releases: usize,
    /// Generated files by path relative to the catalog's base address.
    documents: BTreeMap<String, Vec<u8>>,
    /// Approved images by the same kind of path: the `media` folder and the
    /// record to check the file against again when it is copied.
    images: BTreeMap<String, (PathBuf, record::Image)>,
    /// Every plugin with every candidate, whatever its review state.
    records: Vec<Listing>,
}

impl Snapshot {
    /// Checks that this snapshot can follow the published catalog in the
    /// file `previous`: what was approved once keeps its identity, even
    /// after the approval is withdrawn.
    pub fn check_follows(&self, previous: &Path) -> Result<(), Vec<String>> {
        let catalog = read::file(previous, MAX_CATALOG_BYTES)
            .and_then(|bytes| Catalog::parse(&bytes))
            .map_err(|e| vec![format!("{}: {e}", previous.display())])?;
        let problems = identity::changes(&catalog.listings, &self.records);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }
}

/// Reads and checks the registry at `root`, reporting up to 100 problems.
pub fn load(root: &Path) -> Result<Snapshot, Vec<String>> {
    read::folder(root).map_err(|e| vec![format!("{}: {e}", root.display())])?;
    let mut loader = Loader {
        root,
        problems: Vec::new(),
        identities: Identities::default(),
        snapshot: Snapshot::default(),
    };
    let mut listings = Vec::new();
    let Some(plugins) = loader.entries(&root.join("plugins"), MAX_LISTINGS) else {
        return Err(loader.problems);
    };
    for dir in plugins {
        if loader.problems.len() == MAX_PROBLEMS {
            break;
        }
        loader.snapshot.plugins += 1;
        listings.extend(loader.plugin(&dir));
    }
    if !loader.problems.is_empty() {
        return Err(loader.problems);
    }

    let releases = listings.iter().map(|l| l.releases.len()).sum();
    listings.retain(|l| !l.releases.is_empty());
    listings.sort_by(|a, b| a.id.cmp(&b.id));
    let catalog = Catalog {
        format: FORMAT,
        listings,
    };
    let index = serde_json::to_vec(&catalog).map_err(|e| vec![e.to_string()])?;
    // What a client would refuse is never published.
    Catalog::parse(&index).map_err(|e| vec![e])?;
    let mut snapshot = loader.snapshot;
    snapshot.releases = releases;
    snapshot.documents.insert(CATALOG_FILE.into(), index);
    Ok(snapshot)
}

struct Loader<'a> {
    root: &'a Path,
    problems: Vec<String>,
    identities: Identities,
    snapshot: Snapshot,
}

impl Loader<'_> {
    fn problem(&mut self, path: &Path, problem: impl AsRef<str>) {
        if self.problems.len() == MAX_PROBLEMS {
            return;
        }
        let path = path.strip_prefix(self.root).unwrap_or(path);
        let path = path.display().to_string().replace('\\', "/");
        // A JSON error can quote an entire untrusted field.
        let mut message = format!("{path}: {:.MAX_PROBLEM_BYTES$}", problem.as_ref());
        message.truncate(message.floor_char_boundary(MAX_PROBLEM_BYTES));
        self.problems.push(message);
    }

    fn entries(&mut self, dir: &Path, max: usize) -> Option<Vec<PathBuf>> {
        read::entries(dir, max)
            .inspect_err(|e| self.problem(dir, e))
            .ok()
    }

    fn plugin(&mut self, dir: &Path) -> Option<Listing> {
        for path in self.entries(dir, 16)? {
            if !["plugin.json", "releases", "approvals", "media"]
                .iter()
                .any(|name| path.ends_with(name))
            {
                self.problem(&path, "unexpected file");
                return None;
            }
            if path.ends_with("media") {
                self.entries(&path, MAX_MEDIA_FILES)?;
            }
        }
        let path = dir.join("plugin.json");
        let plugin: record::Plugin = match read::json(&path) {
            Ok(plugin) => plugin,
            Err(e) => {
                self.problem(&path, e);
                return None;
            }
        };
        let mut listing = Listing {
            id: plugin.id,
            publisher: Publisher {
                id: plugin.publisher.id,
                name: plugin.publisher.name,
            },
            badge: plugin.badge,
            repository: plugin.repository,
            releases: Vec::new(),
        };
        let mut problems = listing.problems();
        if problems.is_empty() {
            if dir.file_name() != Some(listing.id.as_ref()) {
                problems.push(format!("is for {}", listing.id));
            }
            problems.extend(identity::problems(&listing));
        }
        if problems.is_empty() {
            problems = self.identities.claim_plugin(&listing);
        }
        if !problems.is_empty() {
            for problem in problems {
                self.problem(&path, problem);
            }
            return None;
        }

        let mut record = listing.clone();
        let approvals = self.approvals(dir, &listing)?;
        for path in self.entries(&dir.join("releases"), MAX_RELEASES)? {
            if self.problems.len() == MAX_PROBLEMS {
                break;
            }
            match self.release(dir, &path, &listing, &approvals) {
                Ok((review, release)) => {
                    if review == Review::Approved {
                        listing.releases.push(release.clone());
                    }
                    record.releases.push(release);
                }
                Err(problems) => {
                    for problem in problems {
                        self.problem(&path, problem);
                    }
                }
            }
        }
        for (version, (path, _)) in approvals {
            if !dir
                .join("releases")
                .join(format!("{version}.json"))
                .exists()
            {
                self.problem(&path, "there is no record of this release");
            }
        }
        listing.releases.sort_by(|a, b| b.version.cmp(&a.version));
        self.snapshot.records.push(record);
        Some(listing)
    }

    /// The valid approvals of a plugin with their files, by version.
    fn approvals(
        &mut self,
        dir: &Path,
        listing: &Listing,
    ) -> Option<BTreeMap<Version, (PathBuf, Approval)>> {
        let folder = dir.join("approvals");
        let mut approvals = BTreeMap::new();
        // A plugin without an approved release has none.
        if std::fs::symlink_metadata(&folder).is_err() {
            return Some(approvals);
        }
        for path in self.entries(&folder, MAX_RELEASES)? {
            let approval: Approval = match read::json(&path) {
                Ok(approval) => approval,
                Err(e) => {
                    self.problem(&path, e);
                    continue;
                }
            };
            let mut problems = approval.problems(listing);
            let file = format!("{}.json", approval.version);
            if path.file_name() != Some(file.as_ref()) {
                problems.push(format!("belongs in {file}"));
            }
            if problems.is_empty() {
                approvals.insert(approval.version.clone(), (path, approval));
                continue;
            }
            for problem in problems {
                self.problem(&path, problem);
            }
        }
        Some(approvals)
    }

    /// Checks one release record, and keeps its files if it is approved.
    fn release(
        &mut self,
        dir: &Path,
        path: &Path,
        listing: &Listing,
        approvals: &BTreeMap<Version, (PathBuf, Approval)>,
    ) -> Result<(Review, deckly_catalog::Release), Vec<String>> {
        let bytes = read::file(path, read::MAX_RECORD_BYTES).map_err(|e| vec![e])?;
        let record: record::Release =
            serde_json::from_slice(&bytes).map_err(|e| vec![e.to_string()])?;

        // Check the identity before copying it into details, paths or errors.
        if !deckly_catalog::valid_id(&record.id) {
            return Err(vec!["bad plugin ID".into()]);
        }
        if !deckly_catalog::stable_version(&record.version) {
            return Err(vec!["release version is not a stable version".into()]);
        }
        let file = format!("{}.json", record.version);
        if path.file_name() != Some(file.as_ref()) {
            return Err(vec![format!("belongs in {file}")]);
        }
        if record.id != listing.id {
            return Err(vec![format!("is for {}", record.id)]);
        }
        if record.source.repository != listing.repository {
            return Err(vec!["the source is not the plugin's repository".into()]);
        }
        let targets = record.packages.iter().flat_map(|p| &p.targets);
        if targets.clone().count() > MAX_TARGETS {
            return Err(vec![format!("more than {MAX_TARGETS} targets")]);
        }
        for target in targets {
            if !TARGETS.contains(&target.target.as_str()) {
                return Err(vec![format!("unknown target {:.128}", target.target)]);
            }
        }

        let (release, details, document) = record.publish().map_err(|e| vec![e])?;
        let mut problems = release.problems(&listing.id);
        problems.extend(details.problems());
        if !problems.is_empty() {
            return Err(problems);
        }
        for package in &release.packages {
            if !identity::is_release_file(&package.url, &listing.repository, &release.version) {
                problems.push(format!(
                    "{:?} is not a file of release v{} in the plugin's repository",
                    package.url, release.version
                ));
            }
        }
        for image in record.media.images() {
            if !image::valid_name(&image.file) {
                problems.push("bad file name for a PNG".into());
            } else if record.review == Review::Approved && !image.redistributable {
                problems.push(format!(
                    "media/{}: no permission to redistribute it",
                    image.file
                ));
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let approval = approvals.get(&record.version).map(|(_, approval)| approval);
        match (record.review, approval) {
            (Review::Approved, None) => {
                return Err(vec![
                    "is approved without a valid record of the approval".into(),
                ]);
            }
            (Review::Approved, Some(approval)) if !approval.covers(&bytes) => {
                return Err(vec!["is not what was approved".into()]);
            }
            (Review::Pending, Some(_)) => {
                return Err(vec!["is pending, but there is an approval of it".into()]);
            }
            _ => {}
        }
        // A candidate's images need not be in the registry.
        let media = dir.join("media");
        if record.review == Review::Approved {
            for image in record.media.images() {
                image::read(&media, image).map_err(|e| vec![e])?;
            }
        }
        let conflicts = self.identities.claim_release(listing, &release);
        if !conflicts.is_empty() {
            return Err(conflicts);
        }
        if record.review != Review::Approved {
            return Ok((record.review, release));
        }
        for image in record.media.images() {
            self.snapshot
                .images
                .insert(image.publish().path(), (media.clone(), image.clone()));
        }
        self.snapshot
            .documents
            .insert(release.details.details_path(), document);
        Ok((record.review, release))
    }
}
