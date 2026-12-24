//! `plugins/<id>/approvals/<version>.json`: who let a release into the
//! catalog, and exactly what they approved.

use crate::record::Review;
use crate::submission::Change;
use deckly_catalog::{Listing, sha256, stable_version};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Files of one candidate, and pushes to one pull request.
const MAX_LIST: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Authorization {
    /// By a maintainer who had no part in the submission.
    #[serde(rename = "independent review")]
    IndependentReview,
    /// By the owner, for a candidate of their own.
    #[serde(rename = "owner authorization, no independent review")]
    Owner,
}

impl Authorization {
    pub fn parse(text: &str) -> Option<Self> {
        [Self::IndependentReview, Self::Owner]
            .into_iter()
            .find(|a| a.text() == text)
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::IndependentReview => "independent review",
            Self::Owner => "owner authorization, no independent review",
        }
    }
}

/// An earlier candidate of the same pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Superseded {
    pub version: Version,
    /// The pull request's commit that proposed it.
    pub head: String,
    /// The GitHub account that pushed that commit.
    pub pushed_by: u64,
    /// SHA-256 of its release record.
    pub record: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub id: String,
    pub version: Version,
    pub publisher: String,
    pub authorization: Authorization,
    /// Accounts are GitHub's numbers.
    pub approver: u64,
    pub approved_at: String,
    /// The run of the approval workflow.
    pub run: u64,
    pub pull_request: u64,
    /// The pull request's approved commit.
    pub head: String,
    /// The registry's commit that the candidate was checked against.
    pub registry: String,
    /// Who opened the pull request.
    pub submitter: u64,
    /// Everybody who pushed to its branch, sorted.
    pub pushers: Vec<u64>,
    /// The confirmed publisher's account.
    pub publisher_account: u64,
    /// The approved workflows that built the packages, sorted.
    pub builders: Vec<String>,
    /// The published release it was compared with.
    pub previous: Option<Version>,
    /// SHA-256 over `files`, as in the submission's report.
    pub candidate: String,
    /// The submitted files, with the release still `pending`.
    pub files: Vec<Change>,
    /// Oldest first.
    pub superseded: Vec<Superseded>,
}

/// The number of a candidate that changes these files.
pub fn candidate(files: &[Change]) -> Result<String, String> {
    let files = serde_json::to_vec(files).map_err(|e| e.to_string())?;
    Ok(sha256(&files))
}

pub fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && is_hex(text)
}

pub fn is_sha256(text: &str) -> bool {
    text.len() == 64 && is_hex(text)
}

fn is_hex(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether the values come in order and none comes twice.
fn is_sorted_set<T: Ord>(values: &[T]) -> bool {
    values.iter().zip(values.iter().skip(1)).all(|(a, b)| a < b)
}

impl Approval {
    /// Everybody whose own candidate this is.
    fn authors(&self) -> BTreeSet<u64> {
        let mut authors: BTreeSet<_> = self.pushers.iter().copied().collect();
        authors.extend([self.submitter, self.publisher_account]);
        authors
    }

    /// What is wrong with the record itself, in the listing it belongs to.
    pub fn problems(&self, listing: &Listing) -> Vec<String> {
        let mut problems = Vec::new();
        let mut check = |ok: bool, problem: &str| {
            if !ok {
                problems.push(problem.to_owned());
            }
        };
        check(self.id == listing.id, "is for another plugin");
        check(
            self.publisher == listing.publisher.id,
            "is for another publisher; moving a plugin needs a separate transfer review",
        );
        check(
            stable_version(&self.version),
            "the version is not a stable version",
        );
        let numbers = [
            self.approver,
            self.run,
            self.pull_request,
            self.submitter,
            self.publisher_account,
        ];
        check(
            numbers.iter().chain(&self.pushers).all(|n| *n != 0),
            "a number is 0",
        );
        check(
            self.approved_at.parse::<jiff::Timestamp>().is_ok(),
            "approved_at is not a time",
        );
        check(
            is_commit(&self.head) && is_commit(&self.registry),
            "head and registry are not full commit hashes",
        );
        check(
            !self.pushers.is_empty()
                && self.pushers.len() <= MAX_LIST
                && is_sorted_set(&self.pushers),
            "pushers is not a sorted list of accounts",
        );
        check(
            !self.builders.is_empty()
                && self.builders.len() <= MAX_LIST
                && is_sorted_set(&self.builders)
                && self.builders.iter().all(|b| {
                    b.len() <= 512 && b.rsplit_once('@').is_some_and(|(_, c)| is_commit(c))
                }),
            "builders is not a sorted list of workflows at a full commit",
        );
        check(
            self.previous
                .as_ref()
                .is_none_or(|v| stable_version(v) && *v != self.version),
            "previous is not another stable version",
        );
        check(
            self.superseded.len() <= MAX_LIST
                && self.superseded.iter().all(|s| {
                    stable_version(&s.version)
                        && is_commit(&s.head)
                        && s.pushed_by != 0
                        && is_sha256(&s.record)
                }),
            "superseded has an entry that is not valid",
        );
        let folder = format!("plugins/{}/", self.id);
        let paths: Vec<_> = self.files.iter().map(|f| &f.path).collect();
        check(
            self.files.len() <= MAX_LIST
                && is_sorted_set(&paths)
                && self.files.iter().all(|f| {
                    f.path.starts_with(&folder) && f.sha256.as_deref().is_some_and(is_sha256)
                }),
            "files is not a sorted list of the plugin's files",
        );
        check(
            candidate(&self.files).is_ok_and(|c| c == self.candidate),
            "the candidate is not the SHA-256 over files",
        );
        // Whatever the policy says today, a record never calls the approval
        // of one's own candidate independent.
        let own = self.authors().contains(&self.approver);
        check(
            own == (self.authorization == Authorization::Owner),
            if own {
                "the approver had a part in the submission, so there was no independent review"
            } else {
                "the owner's own authorization is only for their own candidate"
            },
        );
        problems
    }

    /// Whether `record`, the bytes of an approved release record, is what
    /// was approved. The record names the packages and images by SHA-256.
    pub fn covers(&self, record: &[u8]) -> bool {
        let path = format!("plugins/{}/releases/{}.json", self.id, self.version);
        let approved = self.files.iter().find(|f| f.path == path);
        let submitted = with_review(record, Review::Pending).map(|bytes| sha256(&bytes));
        submitted.is_some() && approved.map(|f| &f.sha256) == Some(&submitted)
    }
}

/// The same release record with another decision, and no other byte changed.
/// None when it does not have the field exactly once and plainly written.
pub fn with_review(record: &[u8], review: Review) -> Option<Vec<u8>> {
    const KEY: &str = "\"review\"";
    let text = std::str::from_utf8(record).ok()?;
    let mut found = None;
    for (at, _) in text.match_indices(KEY) {
        // The end of a text can look like the key, but no colon follows it.
        let Some(rest) = text.get(at + KEY.len()..) else {
            continue;
        };
        let Some(rest) = rest.trim_ascii_start().strip_prefix(':') else {
            continue;
        };
        let rest = rest.trim_ascii_start().strip_prefix('"')?;
        let (old, _) = rest.split_once('"')?;
        if found.is_some() || !old.bytes().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        let start = text.len() - rest.len();
        found = Some((start, start + old.len()));
    }
    let (start, end) = found?;
    Some(
        [text.get(..start)?, review.text(), text.get(end..)?]
            .concat()
            .into_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_decision_changes() {
        let change = |text: &str| {
            with_review(text.as_bytes(), Review::Approved).map(|b| String::from_utf8(b).unwrap())
        };
        assert_eq!(
            change(r#"{"a": "x\"review", "review" : "pending", "b": "\"review\": \"pending\""}"#)
                .as_deref(),
            Some(r#"{"a": "x\"review", "review" : "approved", "b": "\"review\": \"pending\""}"#)
        );
        for bad in [
            r#"{}"#,
            r#"{"review": 1}"#,
            r#"{"review": "pend\u0069ng"}"#,
            r#"{"review": "pending", "review": "pending"}"#,
            r#"{"review": "pend"#,
        ] {
            assert_eq!(change(bad), None, "{bad}");
        }
    }
}
