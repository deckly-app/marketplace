//! Reads and checks the Marketplace registry and generates its catalog.
//!
//! The registry is a folder of records, one plugin per folder:
//! `plugins/<id>/plugin.json`, `plugins/<id>/releases/<version>.json`,
//! `plugins/<id>/approvals/<version>.json`, `plugins/<id>/states/<n>.json` and
//! `plugins/<id>/media/`. See `docs/registry.md`.

mod approval;
mod clients;
mod identity;
mod image;
pub mod publish;
mod read;
mod record;
mod state;
pub mod submission;
mod write;

pub use approval::Authorization;
pub use write::write;

use approval::Approval;
use deckly_catalog::limits::{
    MAX_CATALOG_BYTES, MAX_LISTINGS, MAX_RELEASES, MAX_REVOCATIONS_BYTES, MAX_TARGETS,
};
use deckly_catalog::{
    CATALOG_FILE, Catalog, FORMAT, Listing, Publisher, REVOCATIONS_FILE, Revocations, Withheld,
};
use identity::Identities;
use record::Review;
use semver::Version;
use state::{State, States};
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
    /// Approved releases that are not revoked.
    pub releases: usize,
    /// Generated files by path relative to the catalog's base address.
    documents: BTreeMap<String, Vec<u8>>,
    /// Approved images by the same kind of path: the `media` folder and the
    /// record to check the file against again when it is copied.
    images: BTreeMap<String, (PathBuf, record::Image)>,
    /// Every plugin with every candidate, whatever its review state.
    records: Vec<Listing>,
    /// The later decisions about each plugin.
    states: BTreeMap<String, States>,
    revocations: Revocations,
}

impl Snapshot {
    /// Checks that this snapshot can follow the published catalog in the
    /// file `previous`: what was approved once keeps its identity, even
    /// after the approval is withdrawn, and a published state keeps its
    /// record. The revocations are read from the same folder.
    pub fn check_follows(&self, previous: &Path) -> Result<(), Vec<String>> {
        let catalog = read::file(previous, MAX_CATALOG_BYTES)
            .and_then(|bytes| Catalog::parse(&bytes))
            .map_err(|e| vec![format!("{}: {e}", previous.display())])?;
        let path = previous.with_file_name(REVOCATIONS_FILE);
        let revocations = read::file(&path, MAX_REVOCATIONS_BYTES)
            .and_then(|bytes| Revocations::parse(&bytes))
            .map_err(|e| vec![format!("{}: {e}", path.display())])?;
        let mut problems = identity::changes(catalog.all(), &self.records);
        problems.extend(self.lost_states(&catalog));
        for old in &revocations.revocations {
            if !self.revocations.revocations.contains(old) {
                problems.push(format!(
                    "{} {} is published as revoked, but its record changed or is gone",
                    old.id, old.version
                ));
            }
        }
        problems.truncate(MAX_PROBLEMS);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }

    /// The published states without the record that set them.
    fn lost_states(&self, published: &Catalog) -> Vec<String> {
        let withheld = |state, list: &'_ [Withheld]| -> Vec<_> {
            list.iter()
                .filter(|w| {
                    let states = self.states.get(&w.listing.id);
                    !states.is_some_and(|s| s.was_set(state, &w.since, &w.reason, None))
                })
                .map(|w| w.listing.id.clone())
                .collect()
        };
        let deprecated = published.all().filter(|listing| {
            listing.deprecated.as_ref().is_some_and(|d| {
                let states = self.states.get(&listing.id);
                let instead = d.replacement.as_ref();
                !states.is_some_and(|s| s.was_set(State::Deprecated, &d.since, &d.reason, instead))
            })
        });
        [
            ("unlisted", withheld(State::Unlisted, &published.unlisted)),
            (
                "suspended",
                withheld(State::Suspended, &published.suspended),
            ),
            ("deprecated", deprecated.map(|l| l.id.clone()).collect()),
        ]
        .into_iter()
        .flat_map(|(state, ids)| {
            ids.into_iter().map(move |id| {
                format!("{id} is published as {state}, but the record of that changed or is gone")
            })
        })
        .collect()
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
    let mut catalog = Catalog {
        format: FORMAT,
        listings: Vec::new(),
        unlisted: Vec::new(),
        suspended: Vec::new(),
    };
    let Some(plugins) = loader.entries(&root.join("plugins"), MAX_LISTINGS) else {
        return Err(loader.problems);
    };
    for dir in plugins {
        if loader.problems.len() == MAX_PROBLEMS {
            break;
        }
        loader.snapshot.plugins += 1;
        if let Some(listing) = loader.plugin(&dir) {
            loader.place(listing, &mut catalog);
        }
    }
    loader.replacements();
    if !loader.problems.is_empty() {
        return Err(loader.problems);
    }

    let releases = catalog.all().map(|l| l.releases.len()).sum();
    catalog.listings.sort_by(|a, b| a.id.cmp(&b.id));
    for withheld in [&mut catalog.unlisted, &mut catalog.suspended] {
        withheld.sort_by(|a, b| a.listing.id.cmp(&b.listing.id));
    }
    let index = serde_json::to_vec(&catalog).map_err(|e| vec![e.to_string()])?;
    // What a client would refuse is never published.
    Catalog::parse(&index).map_err(|e| vec![e])?;
    let mut snapshot = loader.snapshot;
    let revoked = &mut snapshot.revocations.revocations;
    for states in snapshot.states.values() {
        revoked.extend(states.revoked.values().cloned());
    }
    let revocations = serde_json::to_vec(&snapshot.revocations).map_err(|e| vec![e.to_string()])?;
    Revocations::parse(&revocations).map_err(|e| vec![e])?;
    snapshot
        .documents
        .insert(REVOCATIONS_FILE.into(), revocations);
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

    /// Puts a listing where its state says. A suspension also hides that it
    /// is unlisted: users with a copy have to see the reason.
    fn place(&self, listing: Listing, catalog: &mut Catalog) {
        if listing.releases.is_empty() {
            return;
        }
        let states = self.snapshot.states.get(&listing.id);
        let state = |pick: fn(&States) -> Option<&state::Since>| states.and_then(pick);
        let (since, list) = if let Some(since) = state(|s| s.suspended.as_ref()) {
            (since, &mut catalog.suspended)
        } else if let Some(since) = state(|s| s.unlisted.as_ref()) {
            (since, &mut catalog.unlisted)
        } else {
            catalog.listings.push(listing);
            return;
        };
        list.push(Withheld {
            since: since.since.clone(),
            reason: since.reason.clone(),
            listing,
        });
    }

    /// Each plugin to use instead of a deprecated one has a record here.
    fn replacements(&mut self) {
        let missing: Vec<_> = self
            .snapshot
            .states
            .iter()
            .filter_map(|(id, states)| {
                let other = states.deprecated.as_ref()?.replacement.as_ref()?;
                let known = self.snapshot.records.iter().any(|r| r.id == *other);
                (!known).then(|| (id.clone(), other.clone()))
            })
            .collect();
        for (id, other) in missing {
            let folder = self.root.join("plugins").join(id).join(state::FOLDER);
            self.problem(&folder, format!("the replacement {other} has no record"));
        }
    }

    fn plugin(&mut self, dir: &Path) -> Option<Listing> {
        for path in self.entries(dir, 16)? {
            if ![
                "plugin.json",
                "releases",
                "approvals",
                "media",
                state::FOLDER,
            ]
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
            deprecated: None,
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

        let states = match States::read(dir, &listing.id) {
            Ok(states) => states,
            Err((path, problem)) => {
                self.problem(&path, problem);
                return None;
            }
        };
        let mut record = listing.clone();
        listing.deprecated.clone_from(&states.deprecated);
        let approvals = self.approvals(dir, &listing)?;
        for path in self.entries(&dir.join("releases"), MAX_RELEASES)? {
            if self.problems.len() == MAX_PROBLEMS {
                break;
            }
            match self.release(dir, &path, &listing, &approvals, &states) {
                Ok((listed, release)) => {
                    if listed {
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
        for version in states.revoked.keys() {
            if !dir
                .join("releases")
                .join(format!("{version}.json"))
                .exists()
            {
                let problem = format!("{version} is revoked, but there is no record of it");
                self.problem(&dir.join(state::FOLDER), problem);
            }
        }
        listing.releases.sort_by(|a, b| b.version.cmp(&a.version));
        self.snapshot.states.insert(record.id.clone(), states);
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

    /// Checks one release record, and keeps its files if it is approved and
    /// not revoked. Returns whether it is, with the release.
    fn release(
        &mut self,
        dir: &Path,
        path: &Path,
        listing: &Listing,
        approvals: &BTreeMap<Version, (PathBuf, Approval)>,
        states: &States,
    ) -> Result<(bool, deckly_catalog::Release), Vec<String>> {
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
        if let Some(problem) = states.problem(&release, approval.is_some()) {
            return Err(vec![problem.into()]);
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
        // A revocation wins over any approval.
        if record.review != Review::Approved || states.revoked.contains_key(&release.version) {
            return Ok((false, release));
        }
        for image in record.media.images() {
            self.snapshot
                .images
                .insert(image.publish().path(), (media.clone(), image.clone()));
        }
        self.snapshot
            .documents
            .insert(release.details.details_path(), document);
        Ok((true, release))
    }
}
