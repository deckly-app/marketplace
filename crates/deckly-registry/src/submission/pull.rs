//! A submission's pull request: what it proposes now, who pushed it, what
//! it proposed before and whether it is the plugin's only one.

use super::diff::MAX_CHANGES;
use super::github::{Account, GitHub, is_hex};
use super::outside::{Failure, Outside, RAW};
use super::{Policy, candidate};
use crate::approval::{Superseded, is_commit};
use crate::{identity, read};
use semver::Version;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::Path;

/// Entries on one page of GitHub's lists, the most it gives.
const PAGE: usize = 100;
/// Pages of open pull requests, and of the files of one.
const MAX_PAGES: usize = 10;
/// Files that GitHub names when it compares commits; it leaves out more.
const MAX_COMPARED: usize = 300;

/// The state of one open pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pull {
    /// The registry, `owner/name`.
    pub repository: String,
    pub number: u64,
    pub head: String,
    /// The tip of the registry's default branch.
    pub base: String,
    /// The commit that merges `head` into `base`.
    pub merge: String,
    /// Who opened it.
    pub submitter: u64,
    /// Every push to its branch, oldest first. Never empty.
    pushes: Vec<Push>,
    /// Who made the last one.
    pub pushed_by: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Push {
    commit: String,
    by: u64,
}

#[derive(Deserialize)]
struct Defaults {
    default_branch: String,
}

#[derive(Deserialize)]
struct Found {
    state: String,
    user: Account,
    head: Head,
    base: Base,
    merge_commit_sha: Option<String>,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
    #[serde(rename = "ref")]
    branch: String,
    /// None when the fork was deleted.
    repo: Option<Named>,
}

#[derive(Deserialize)]
struct Named {
    full_name: String,
}

#[derive(Deserialize)]
struct Base {
    #[serde(rename = "ref")]
    branch: String,
}

#[derive(Deserialize)]
struct Reference {
    object: Sha,
}

#[derive(Deserialize)]
struct Commit {
    parents: Vec<Sha>,
}

#[derive(Deserialize)]
struct Sha {
    sha: String,
}

#[derive(Deserialize)]
struct Activity {
    after: String,
    #[serde(rename = "ref")]
    branch: String,
    /// None when the account was deleted.
    actor: Option<Account>,
}

#[derive(Deserialize)]
struct Open {
    number: u64,
    user: Option<Account>,
}

#[derive(Deserialize)]
struct Compared {
    files: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    filename: String,
    sha: Option<String>,
    status: String,
}

fn failed(what: &str) -> impl Fn(Failure) -> String {
    move |failure| match failure {
        Failure::Missing => format!("{what} does not exist, or is not public"),
        Failure::NotRun(e) => format!("could not read {what}: {e}"),
    }
}

impl Pull {
    /// Asks GitHub for the state right now. Whatever is not certain is an
    /// error.
    pub fn read(outside: &dyn Outside, repository: &str, number: u64) -> Result<Self, String> {
        if !identity::is_repository_name(repository) {
            return Err("the registry's name is not <owner>/<name>".into());
        }
        let github = GitHub {
            outside,
            name: repository,
        };
        let what = format!("pull request {number}");
        let found: Found = github
            .json(&format!("/pulls/{number}"))
            .map_err(failed(&what))?;
        if found.state != "open" {
            return Err(format!("{what} is not open"));
        }
        let head = found.head.sha;
        if !is_commit(&head) {
            return Err(format!("{what} has no commit"));
        }

        let defaults: Defaults = github.json("").map_err(failed("the registry"))?;
        let branch = defaults.default_branch;
        if found.base.branch != branch {
            return Err(format!("{what} is not for the branch {branch}"));
        }
        let tip: Reference = github
            .json(&format!("/git/ref/heads/{branch}"))
            .map_err(failed("the registry's default branch"))?;
        let base = tip.object.sha;
        let merge = found
            .merge_commit_sha
            .filter(|m| is_commit(m))
            .ok_or_else(|| format!("{what} cannot be merged, or GitHub has not tried yet"))?;
        let merged: Commit = github
            .json(&format!("/git/commits/{merge}"))
            .map_err(failed("the merge commit"))?;
        // GitHub makes it in the background, so it can be an old one.
        if !merged.parents.iter().map(|p| &p.sha).eq([&base, &head]) {
            return Err(format!(
                "GitHub has not merged {what} with the newest registry yet: try again, or update \
                 its branch"
            ));
        }

        let Some(Named { full_name: fork }) = found.head.repo else {
            return Err(format!("the repository that {what} comes from is gone"));
        };
        let pushes = pushes(outside, &fork, &found.head.branch)?;
        // The author of a commit can be made up, and who opened the pull
        // request need not be who pushed: only GitHub's own log counts.
        let pushed_by = match pushes.last() {
            Some(last) if last.commit == head => last.by,
            _ => {
                return Err(format!(
                    "GitHub does not say yet who pushed the commit {head}: try again"
                ));
            }
        };
        Ok(Self {
            repository: repository.to_owned(),
            number,
            head,
            base,
            merge,
            submitter: found.user.id,
            pushes,
            pushed_by,
        })
    }

    /// Whether the two checkouts are the ones to compare.
    pub fn is_checked_out(&self, registry: &Path, submitted: &Path) -> Result<(), String> {
        for (what, checkout, commit) in [
            ("the registry's checkout", registry, &self.base),
            ("the submission's checkout", submitted, &self.merge),
        ] {
            let found = read::checked_out(checkout).map_err(|e| format!("{what}: {e}"))?;
            if found != *commit {
                return Err(format!("{what} is {found}, but {commit} is the newest"));
            }
        }
        Ok(())
    }

    /// Everybody who pushed to the branch, sorted.
    pub fn pushers(&self) -> Vec<u64> {
        let pushers: BTreeSet<_> = self.pushes.iter().map(|p| p.by).collect();
        pushers.into_iter().collect()
    }

    fn github<'a>(&'a self, outside: &'a dyn Outside) -> GitHub<'a> {
        GitHub {
            outside,
            name: &self.repository,
        }
    }

    /// An older open pull request for the same plugin: that one is the
    /// active submission. One by somebody who may not submit for the plugin
    /// does not count, or a stranger could block a publisher. `publisher` is
    /// the one the registry has for the plugin.
    pub(super) fn older(
        &self,
        outside: &dyn Outside,
        policy: &Policy,
        id: &str,
        publisher: Option<&str>,
    ) -> Result<Option<u64>, String> {
        let github = self.github(outside);
        let folder = format!("plugins/{}/", id.to_ascii_lowercase());
        for page in 1..=MAX_PAGES {
            let open: Vec<Open> = github
                .json(&format!(
                    "/pulls?state=open&sort=created&direction=asc&per_page={PAGE}&page={page}"
                ))
                .map_err(failed("the open pull requests"))?;
            for other in &open {
                if other.number >= self.number {
                    return Ok(None);
                }
                let by = other.user.as_ref().map(|user| user.id);
                if by.is_some_and(|by| policy.may_submit(publisher, by))
                    && touches(&github, other.number, &folder)?
                {
                    return Ok(Some(other.number));
                }
            }
            if open.len() < PAGE {
                // This pull request itself has to be in the list.
                return Err("GitHub does not list this pull request as open: try again".into());
            }
        }
        Err(format!(
            "the registry has more than {} open pull requests",
            MAX_PAGES * PAGE
        ))
    }

    /// The candidates for the plugin `id` that this pull request proposed
    /// before the current one, oldest first, each with its release record.
    pub fn superseded(
        &self,
        outside: &dyn Outside,
        id: &str,
    ) -> Result<Vec<(Superseded, Vec<u8>)>, String> {
        let current = self.proposed(outside, id, &self.head)?;
        let mut asked = BTreeSet::from([&self.head]);
        let mut seen = BTreeSet::from([current]);
        let mut superseded = Vec::new();
        for push in &self.pushes {
            if !asked.insert(&push.commit) {
                continue;
            }
            let proposed = self.proposed(outside, id, &push.commit)?;
            if seen.contains(&proposed) {
                continue;
            }
            for (path, blob) in &proposed {
                let version = candidate(path)
                    .and_then(|(_, version)| Version::parse(version).ok())
                    .filter(deckly_catalog::stable_version);
                // Other names are not a release's.
                let Some(version) = version else { continue };
                let record = outside
                    .github(
                        &format!("repos/{}/git/blobs/{blob}", self.repository),
                        RAW,
                        read::MAX_RECORD_BYTES,
                    )
                    .map_err(failed("an earlier candidate"))
                    .map_err(|e| format!("{e}; a new pull request starts without it"))?;
                superseded.push((
                    Superseded {
                        version,
                        head: push.commit.clone(),
                        pushed_by: push.by,
                        record: deckly_catalog::sha256(&record),
                    },
                    record,
                ));
            }
            seen.insert(proposed);
            if superseded.len() > MAX_CHANGES {
                return Err(format!(
                    "it replaced more than {MAX_CHANGES} candidates: open a new pull request"
                ));
            }
        }
        Ok(superseded)
    }

    /// The files of the plugin that `commit` proposes, with their git
    /// hashes. GitHub keeps commits that a forced push replaced.
    fn proposed(
        &self,
        outside: &dyn Outside,
        id: &str,
        commit: &str,
    ) -> Result<BTreeSet<(String, String)>, String> {
        let compared: Compared = self
            .github(outside)
            .json(&format!("/compare/{}...{commit}", self.base))
            .map_err(failed("an earlier candidate"))?;
        if compared.files.len() >= MAX_COMPARED {
            return Err(format!(
                "the commit {commit} changes too many files to see what it proposed: open a new \
                 pull request"
            ));
        }
        let folder = format!("plugins/{id}/");
        Ok(compared
            .files
            .into_iter()
            .filter(|f| f.status != "removed" && f.filename.starts_with(&folder))
            .filter_map(|f| Some((f.filename, f.sha.filter(|sha| is_hex(sha))?)))
            .collect())
    }
}

/// GitHub's log of pushes to a branch, oldest first. It names the account
/// that pushed, which commits do not.
fn pushes(outside: &dyn Outside, fork: &str, branch: &str) -> Result<Vec<Push>, String> {
    if !identity::is_repository_name(fork) {
        return Err("GitHub's name of the fork is not as expected".into());
    }
    let github = GitHub {
        outside,
        name: fork,
    };
    let full = format!("refs/heads/{branch}");
    let encoded: String = url::form_urlencoded::byte_serialize(full.as_bytes()).collect();
    let log: Vec<Activity> = github
        .json(&format!("/activity?ref={encoded}&per_page={PAGE}"))
        .map_err(failed("who pushed to the pull request"))?;
    if log.len() >= PAGE {
        return Err(format!(
            "the branch had {PAGE} or more pushes, too many to check: open a new pull request \
             from a new branch"
        ));
    }
    let mut pushes = Vec::new();
    for entry in log.into_iter().rev() {
        if entry.branch != full || !is_commit(&entry.after) {
            return Err("GitHub's log of pushes is not as expected".into());
        }
        let Some(actor) = entry.actor else {
            return Err("GitHub does not say who made one of the pushes".into());
        };
        // The branch was deleted.
        if entry.after.bytes().all(|b| b == b'0') {
            continue;
        }
        pushes.push(Push {
            commit: entry.after,
            by: actor.id,
        });
    }
    Ok(pushes)
}

/// Whether a pull request changes a file in `folder`, which is lowercase.
fn touches(github: &GitHub, number: u64, folder: &str) -> Result<bool, String> {
    for page in 1..=MAX_PAGES {
        let files: Vec<File> = github
            .json(&format!(
                "/pulls/{number}/files?per_page={PAGE}&page={page}"
            ))
            .map_err(failed(&format!("the files of pull request {number}")))?;
        if files
            .iter()
            .any(|f| f.filename.to_ascii_lowercase().starts_with(folder))
        {
            return Ok(true);
        }
        if files.len() < PAGE {
            break;
        }
    }
    Ok(false)
}
