//! Who owns which ID, repository and package.

use deckly_catalog::{Badge, Listing, Release};
use semver::Version;
use std::collections::BTreeMap;

/// The registry's own rules for one plugin's identity.
pub fn problems(listing: &Listing) -> Vec<String> {
    let mut problems = Vec::new();
    let id = listing.id.to_ascii_lowercase();
    if !id.contains('.') {
        problems.push(format!("{} is not a reverse-DNS ID", listing.id));
    }
    let reserved = id == "com.deckly" || id.starts_with("com.deckly.");
    if reserved != (listing.badge == Badge::Deckly) {
        problems.push("the Deckly badge is reserved for com.deckly.* IDs, and they need it".into());
    }
    if !is_repository(&listing.repository) {
        problems.push("the repository is not https://github.com/<owner>/<name>".into());
    }
    problems
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('.')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn is_repository(url: &str) -> bool {
    url.strip_prefix("https://github.com/")
        .is_some_and(is_repository_name)
}

/// Whether `name` is `<owner>/<name>` on GitHub.
pub fn is_repository_name(name: &str) -> bool {
    name.split_once('/')
        .is_some_and(|(owner, name)| is_name(owner) && is_name(name) && !name.ends_with(".git"))
}

/// Whether `url` is a file attached to the GitHub release `v<version>`:
/// never a floating address, never another repository.
pub fn is_release_file(url: &str, repository: &str, version: &Version) -> bool {
    url.strip_prefix(repository)
        .and_then(|rest| rest.strip_prefix(&format!("/releases/download/v{version}/")))
        .is_some_and(|file| is_name(file) && file.ends_with(".decklyPlugin"))
}

/// How the registry's `records` contradict what is already `published`.
pub fn changes<'a>(
    published: impl Iterator<Item = &'a Listing>,
    records: &[Listing],
) -> Vec<String> {
    let mut problems = Vec::new();
    for old in published {
        if problems.len() >= crate::MAX_PROBLEMS {
            break;
        }
        let id = &old.id;
        let Some(new) = records.iter().find(|l| l.id == *id) else {
            problems.push(format!("{id} is published but has no record"));
            continue;
        };
        if new.publisher.id != old.publisher.id {
            problems.push(format!("{id} is published with another publisher"));
        }
        if new.repository != old.repository {
            problems.push(format!("{id} is published from another repository"));
        }
        for old in &old.releases {
            if problems.len() >= crate::MAX_PROBLEMS {
                break;
            }
            let version = &old.version;
            match new.releases.iter().find(|r| r.version == *version) {
                None => problems.push(format!("{id} {version} is published but has no record")),
                Some(new)
                    if new.packages != old.packages
                        || new.source != old.source
                        || new.protocol != old.protocol =>
                {
                    problems.push(format!(
                        "{id} {version} is published with another package, source or protocol"
                    ));
                }
                Some(_) => {}
            }
        }
    }
    problems.truncate(crate::MAX_PROBLEMS);
    problems
}

/// Everything claimed so far, over all plugins and all candidates. Keys
/// that GitHub or a file system compares without case are lowercase.
#[derive(Debug, Default)]
pub struct Identities {
    plugins: BTreeMap<String, String>,
    /// Publisher ID to its name and one of its plugins.
    publishers: BTreeMap<String, (String, String)>,
    /// Repository to its publisher and one of its plugins.
    repositories: BTreeMap<String, (String, String)>,
    actions: BTreeMap<String, String>,
    /// Package SHA-256 and URL to the release that has it.
    packages: BTreeMap<String, String>,
}

impl Identities {
    pub fn claim_plugin(&mut self, listing: &Listing) -> Vec<String> {
        let mut problems = Vec::new();
        let id = &listing.id;
        let publisher = &listing.publisher;
        if let Some(other) = self.plugins.insert(id.to_ascii_lowercase(), id.clone()) {
            problems.push(format!("{id} differs from {other} only in case"));
        }
        let (name, other) = self
            .publishers
            .entry(publisher.id.to_ascii_lowercase())
            .or_insert_with(|| (publisher.name.clone(), id.clone()));
        if *name != publisher.name {
            problems.push(format!(
                "publisher {} has another name in {other}",
                publisher.id
            ));
        }
        let (owner, other) = self
            .repositories
            .entry(listing.repository.to_ascii_lowercase())
            .or_insert_with(|| (publisher.id.clone(), id.clone()));
        if *owner != publisher.id {
            problems.push(format!(
                "the repository belongs to another publisher in {other}"
            ));
        }
        problems
    }

    pub fn claim_release(&mut self, listing: &Listing, release: &Release) -> Vec<String> {
        let mut problems = Vec::new();
        for action in &release.actions {
            let owner = self
                .actions
                .entry(action.id.to_ascii_lowercase())
                .or_insert_with(|| listing.id.clone());
            if *owner != listing.id {
                problems.push(format!("{} is an action of {owner}", action.id));
            }
        }
        let this = format!("{} {}", listing.id, release.version);
        for package in &release.packages {
            for key in [package.sha256.clone(), package.url.to_ascii_lowercase()] {
                if let Some(other) = self.packages.insert(key, this.clone()) {
                    problems.push(format!("has the same package as {other}"));
                }
            }
        }
        problems.dedup();
        problems
    }
}
