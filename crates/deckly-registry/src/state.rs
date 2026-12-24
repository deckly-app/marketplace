//! `plugins/<id>/states/<n>.json`: what maintainers decided about a plugin
//! after its releases were approved. Records are only added, numbered from
//! 1: lifting a state is a record too, so the history stays.

use crate::read;
use deckly_catalog::limits::{self, MAX_REASON_CHARS};
use deckly_catalog::{Deprecated, Release, Revocation, stable_version, valid_id, valid_time};
use semver::Version;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The folder with the records of one plugin.
pub const FOLDER: &str = "states";
const MAX_STATES: usize = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Not shown; copies that users have may still update.
    Unlisted,
    /// Shown with a warning; can still be installed.
    Deprecated,
    /// Shown with the reason; not installed or updated. Copies keep working.
    Suspended,
    /// One release: its copies are blocked, for good.
    Revoked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Set,
    Lift,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    pub state: State,
    pub change: Change,
    /// GitHub's number of the account that decided it.
    pub account: u64,
    pub at: String,
    /// Public: users see it.
    pub reason: String,
    /// Another plugin to use instead of a deprecated one.
    pub replacement: Option<String>,
    /// The revoked release, and the SHA-256 of all its packages.
    pub version: Option<Version>,
    #[serde(default, deserialize_with = "limits::packages")]
    pub packages: Vec<String>,
}

/// The time and reason of a state in force.
#[derive(Clone, Debug)]
pub struct Since {
    pub since: String,
    pub reason: String,
}

/// All records of one plugin, and what follows from them.
#[derive(Debug, Default)]
pub struct States {
    pub records: Vec<Record>,
    pub unlisted: Option<Since>,
    pub deprecated: Option<Deprecated>,
    pub suspended: Option<Since>,
    pub revoked: BTreeMap<Version, Revocation>,
}

impl Record {
    fn problem(&self, id: &str) -> Option<&'static str> {
        let revokes = self.state == State::Revoked;
        let instead = self.state == State::Deprecated && self.change == Change::Set;
        let reason = &self.reason;
        [
            (self.id == id, "is for another plugin"),
            (self.account != 0, "the account is 0"),
            // The one form that clients accept, and a day that exists.
            (
                valid_time(&self.at)
                    && self
                        .at
                        .parse::<jiff::Timestamp>()
                        .is_ok_and(|time| time.to_string() == self.at),
                "`at` is not a time like 2026-01-31T12:00:00Z",
            ),
            (
                !reason.trim().is_empty()
                    && reason.chars().count() <= MAX_REASON_CHARS
                    && !reason.contains(char::is_control),
                "the reason is not one line of 1 to 500 characters",
            ),
            (
                self.replacement.is_none() || instead,
                "only a deprecation has a replacement",
            ),
            (
                self.replacement
                    .as_ref()
                    .is_none_or(|other| valid_id(other) && other != id),
                "the replacement is not another plugin",
            ),
            (
                !revokes || self.change == Change::Set,
                "a revocation is permanent",
            ),
            (
                revokes == self.version.is_some() && revokes != self.packages.is_empty(),
                "a revocation, and nothing else, names a version and its packages",
            ),
            (
                self.version.as_ref().is_none_or(stable_version),
                "the version is not a stable version",
            ),
        ]
        .into_iter()
        .find_map(|(ok, problem)| (!ok).then_some(problem))
    }
}

impl States {
    /// Reads and checks the records of the plugin `id` in its folder `dir`.
    /// Most plugins have none.
    pub fn read(dir: &Path, id: &str) -> Result<Self, (PathBuf, String)> {
        let folder = dir.join(FOLDER);
        let mut states = Self::default();
        if std::fs::symlink_metadata(&folder).is_err() {
            return Ok(states);
        }
        let files = read::entries(&folder, MAX_STATES).map_err(|e| (folder.clone(), e))?;
        let paths: Vec<_> = (1..=files.len())
            .map(|n| folder.join(format!("{n}.json")))
            .collect();
        // A gap means that a record was removed.
        if paths.iter().collect::<BTreeSet<_>>() != files.iter().collect() {
            let problem = format!("the records are not numbered 1 to {}", files.len());
            return Err((folder, problem));
        }
        for path in paths {
            let added = read::json::<Record>(&path).and_then(|record| match record.problem(id) {
                Some(problem) => Err(problem.into()),
                None => states.add(record),
            });
            added.map_err(|e| (path, e))?;
        }
        Ok(states)
    }

    fn add(&mut self, record: Record) -> Result<(), String> {
        // Times of this form sort as text.
        if self.records.last().is_some_and(|last| last.at >= record.at) {
            return Err("is not later than the record before".into());
        }
        let since = Since {
            since: record.at.clone(),
            reason: record.reason.clone(),
        };
        let set = record.change == Change::Set;
        let before = match record.state {
            State::Unlisted => replace(&mut self.unlisted, set.then_some(since)),
            State::Suspended => replace(&mut self.suspended, set.then_some(since)),
            State::Deprecated => {
                let deprecated = Deprecated {
                    since: since.since,
                    reason: since.reason,
                    replacement: record.replacement.clone(),
                };
                replace(&mut self.deprecated, set.then_some(deprecated))
            }
            State::Revoked => {
                let version = record.version.clone().ok_or("names no version")?;
                let mut packages = record.packages.clone();
                packages.sort();
                let revocation = Revocation {
                    id: record.id.clone(),
                    version: version.clone(),
                    packages,
                    reason: since.reason,
                    since: since.since,
                };
                self.revoked.insert(version, revocation).is_some()
            }
        };
        match (before, set) {
            (true, true) => return Err("sets what is already set".into()),
            (false, false) => return Err("lifts what is not set".into()),
            _ => {}
        }
        self.records.push(record);
        Ok(())
    }

    /// Why this release does not fit its revocation, if it has one.
    /// `approved`: it has an approval, maybe withdrawn since.
    pub fn problem(&self, release: &Release, approved: bool) -> Option<&'static str> {
        let revoked = self.revoked.get(&release.version)?;
        let mut packages: Vec<_> = release.packages.iter().map(|p| &p.sha256).collect();
        packages.sort();
        if !approved {
            return Some("is revoked in `states`, but was never approved");
        }
        (!packages.into_iter().eq(&revoked.packages))
            .then_some("its packages are not the ones that `states` revokes")
    }

    /// Whether a record set this state: one that was published still has to
    /// be there, lifted or not.
    pub fn was_set(
        &self,
        state: State,
        since: &str,
        reason: &str,
        replacement: Option<&String>,
    ) -> bool {
        self.records.iter().any(|r| {
            (r.state, r.change) == (state, Change::Set)
                && r.at == since
                && r.reason == reason
                && r.replacement.as_ref() == replacement
        })
    }
}

fn replace<T>(place: &mut Option<T>, new: Option<T>) -> bool {
    std::mem::replace(place, new).is_some()
}
