//! Reads and checks the Marketplace registry and generates its catalog.
//!
//! The registry is a folder of records, one plugin per folder:
//! `plugins/<id>/plugin.json`, `plugins/<id>/releases/<version>.json` and
//! `plugins/<id>/media/`. See `docs/registry.md`.

mod identity;
mod image;
mod read;
mod record;
mod write;

pub use write::write;

use deckly_catalog::limits::{MAX_CATALOG_BYTES, MAX_LISTINGS, MAX_RELEASES};
use deckly_catalog::{CATALOG_FILE, Catalog, FORMAT, Listing, Publisher};
use identity::Identities;
use record::Review;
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

/// Reads and checks the registry at `root`. Every problem names its file.
pub fn load(root: &Path) -> Result<Snapshot, Vec<String>> {
    let mut loader = Loader {
        root,
        problems: Vec::new(),
        identities: Identities::default(),
        snapshot: Snapshot::default(),
    };
    let mut listings = Vec::new();
    for dir in loader.entries(&root.join("plugins"), MAX_LISTINGS) {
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
    fn problem(&mut self, path: &Path, problem: impl std::fmt::Display) {
        let path = path.strip_prefix(self.root).unwrap_or(path);
        let path = path.display().to_string().replace('\\', "/");
        self.problems.push(format!("{path}: {problem}"));
    }

    fn entries(&mut self, dir: &Path, max: usize) -> Vec<PathBuf> {
        read::entries(dir, max).unwrap_or_else(|e| {
            self.problem(dir, e);
            Vec::new()
        })
    }

    fn plugin(&mut self, dir: &Path) -> Option<Listing> {
        for path in self.entries(dir, 16) {
            if !["plugin.json", "releases", "media"]
                .iter()
                .any(|name| path.ends_with(name))
            {
                self.problem(&path, "unexpected file");
            }
            if path.ends_with("media") {
                self.entries(&path, MAX_MEDIA_FILES);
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
        if dir.file_name() != Some(listing.id.as_ref()) {
            self.problem(&path, format!("is for {}", listing.id));
        }
        let problems = [
            listing.problems(),
            identity::problems(&listing),
            self.identities.claim_plugin(&listing),
        ];
        for problem in problems.concat() {
            self.problem(&path, problem);
        }

        let mut record = listing.clone();
        for path in self.entries(&dir.join("releases"), MAX_RELEASES) {
            match self.release(dir, &path, &listing) {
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
        listing.releases.sort_by(|a, b| b.version.cmp(&a.version));
        self.snapshot.records.push(record);
        Some(listing)
    }

    /// Checks one release record, and keeps its files if it is approved.
    fn release(
        &mut self,
        dir: &Path,
        path: &Path,
        listing: &Listing,
    ) -> Result<(Review, deckly_catalog::Release), Vec<String>> {
        let record: record::Release = read::json(path).map_err(|e| vec![e])?;
        let (release, details, document) = record.publish().map_err(|e| vec![e])?;
        let mut problems = release.problems(&listing.id);
        problems.extend(details.problems());

        let file = format!("{}.json", record.version);
        if path.file_name() != Some(file.as_ref()) {
            problems.push(format!("belongs in {file}"));
        }
        if record.id != listing.id {
            problems.push(format!("is for {}", record.id));
        }
        if record.source.repository != listing.repository {
            problems.push("the source is not the plugin's repository".into());
        }
        for package in &release.packages {
            if !identity::is_release_file(&package.url, &listing.repository, &release.version) {
                problems.push(format!(
                    "{:?} is not a file of release v{} in the plugin's repository",
                    package.url, release.version
                ));
            }
        }
        for target in release.packages.iter().flat_map(|p| &p.targets) {
            if !TARGETS.contains(&target.target.as_str()) {
                problems.push(format!("unknown target {:?}", target.target));
            }
        }
        problems.extend(self.identities.claim_release(listing, &release));

        let media = dir.join("media");
        for image in record.media.images() {
            if !image::valid_name(&image.file) {
                problems.push(format!("bad file name {:?} for a PNG", image.file));
                continue;
            }
            // A candidate's images need not be in the registry.
            if record.review != Review::Approved {
                continue;
            }
            if !image.redistributable {
                problems.push(format!(
                    "media/{}: no permission to redistribute it",
                    image.file
                ));
            }
            if let Err(e) = image::read(&media, image) {
                problems.push(e);
            }
        }
        if !problems.is_empty() {
            return Err(problems);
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
