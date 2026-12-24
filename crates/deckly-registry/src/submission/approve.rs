//! Approves exactly one candidate, or refuses.
//!
//! Nothing from an earlier report or a comment is used. Everything is asked
//! and checked again, and the answer is the exact files to write.

use super::diff::Change;
use super::github::{Account, GitHub};
use super::pull::Pull;
use super::{Examined, Outside, Policy, Status, examine, policy, published};
use crate::approval::{Approval, Authorization, is_commit, is_sha256, with_review};
use crate::read;
use crate::record::Review;
use deckly_catalog::limits::MAX_BANNER_BYTES;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The only workflow whose runs approve.
pub const WORKFLOW: &str = ".github/workflows/approve-submission.yml";

/// What a maintainer approves, as the report names it.
#[derive(Clone, Debug)]
pub struct Request {
    /// The registry on GitHub, `owner/name`.
    pub repository: String,
    pub pull_request: u64,
    pub head: String,
    pub candidate: String,
    pub authorization: Authorization,
    /// The run of the approval workflow. GitHub says who started it.
    pub run: u64,
}

/// What to write to the registry.
#[derive(Debug)]
pub struct Approved {
    /// By path from the registry's root.
    pub files: BTreeMap<String, Vec<u8>>,
    /// For the commit.
    pub message: String,
}

#[derive(Deserialize)]
struct Run {
    event: String,
    path: String,
    run_attempt: u64,
    head_sha: String,
    created_at: String,
    actor: Account,
    triggering_actor: Account,
}

/// Checks the candidate again and returns the files that approve it.
/// `registry` and `submitted` are as for `check_pull`.
pub fn approve(
    registry: &Path,
    submitted: &Path,
    request: &Request,
    outside: &dyn Outside,
) -> Result<Approved, Vec<String>> {
    let one = |problem: String| vec![problem];
    if !is_commit(&request.head) || !is_sha256(&request.candidate) {
        return Err(one("the head or the candidate is not a full hash".into()));
    }
    let policy = policy(registry).map_err(one)?;
    let pull = Pull::read(outside, &request.repository, request.pull_request).map_err(one)?;
    let run = started(outside, request, &pull).map_err(one)?;
    if pull.head != request.head {
        return Err(one(format!(
            "the pull request is now at {}, not at the approved {}",
            pull.head, request.head
        )));
    }
    pull.is_checked_out(registry, submitted).map_err(one)?;

    let Examined {
        report,
        changes,
        superseded,
    } = examine(registry, submitted, pull.submitter, Some(&pull), outside).map_err(one)?;
    if report.candidate != request.candidate {
        return Err(one(format!(
            "the candidate is now {}, not the approved one",
            report.candidate
        )));
    }
    if report.blockers.count > 0 || report.checks.is_empty() {
        let mut problems: Vec<_> = report
            .blockers
            .first
            .iter()
            .map(|b| b.text.clone())
            .collect();
        problems.push(format!("{} blockers", report.blockers.count));
        return Err(problems);
    }
    let passed = |status: &Status| matches!(status, Status::Passed | Status::Warnings);
    if !report.checks.iter().all(|(_, status)| passed(status)) {
        return Err(one("a mandatory check did not pass".into()));
    }
    let (Some(id), Some(version), Some(facts)) = (report.id, report.version, report.facts) else {
        return Err(one("the report is not complete".into()));
    };
    let publisher = policy
        .publishers
        .get(&facts.publisher)
        .ok_or_else(|| one("the publisher is not confirmed".into()))?;

    let approver = run.actor.id;
    let mut authors = pull.pushers();
    authors.extend([pull.submitter, publisher.account]);
    authorize(&policy, request.authorization, approver, &authors).map_err(one)?;

    let mut builders = Vec::new();
    for package in &facts.packages {
        let builder = package.builder.clone();
        builders.push(builder.ok_or_else(|| one("a package has no approved builder".into()))?);
    }
    builders.sort();
    builders.dedup();
    let parse = |v: &str| semver::Version::parse(v).map_err(|e| one(e.to_string()));
    let approval = Approval {
        id: id.clone(),
        version: parse(&version)?,
        publisher: facts.publisher,
        authorization: request.authorization,
        approver,
        approved_at: run.created_at,
        run: request.run,
        pull_request: pull.number,
        head: pull.head.clone(),
        registry: pull.base.clone(),
        submitter: pull.submitter,
        pushers: pull.pushers(),
        publisher_account: publisher.account,
        builders,
        previous: facts
            .previous
            .map(|(version, _)| parse(&version))
            .transpose()?,
        candidate: report.candidate,
        files: changes,
        superseded: superseded.iter().map(|(s, _)| s.clone()).collect(),
    };
    let mut files = submitted_files(submitted, &approval).map_err(one)?;
    let mut record = serde_json::to_vec_pretty(&approval).map_err(|e| one(e.to_string()))?;
    record.push(b'\n');
    files.insert(format!("plugins/{id}/approvals/{version}.json"), record);

    // Try the result before anybody writes it.
    let stage = tempfile::tempdir().map_err(|e| one(e.to_string()))?;
    let root = stage.path();
    copy(&submitted.join("plugins"), &root.join("plugins"), 0).map_err(one)?;
    for (path, bytes) in &files {
        save(root, path, bytes).map_err(one)?;
    }
    crate::load(root)?;

    // Keep the newest record of each replaced version. A version that was
    // decided earlier stays as it is, and a record that the registry could
    // not hold is only listed in the approval.
    let (listed, known) = published(&registry.join("plugins").join(&id)).map_err(one)?;
    let mut replaced = BTreeMap::new();
    for (earlier, record) in superseded {
        replaced.insert(earlier.version, record);
    }
    for (old, record) in replaced {
        let decided = known
            .iter()
            .any(|r| r.version == old && r.review != Review::Pending);
        if old == approval.version || decided {
            continue;
        }
        let Some(record) = with_review(&record, Review::Superseded) else {
            continue;
        };
        let path = format!("plugins/{id}/releases/{old}.json");
        let place = root.join(&path);
        let before = place
            .exists()
            .then(|| read::file(&place, read::MAX_RECORD_BYTES))
            .transpose()
            .map_err(one)?;
        save(root, &path, &record).map_err(one)?;
        if crate::load(root).is_ok() {
            files.insert(path, record);
        } else if let Some(before) = before {
            save(root, &path, &before).map_err(one)?;
        } else {
            fs::remove_file(&place).map_err(|e| one(e.to_string()))?;
        }
    }
    crate::load(root)?;

    // The checks take minutes.
    let now = Pull::read(outside, &request.repository, request.pull_request).map_err(one)?;
    if now != pull {
        return Err(one(
            "the pull request or the registry changed during the checks".into(),
        ));
    }
    let publisher = listed.as_ref().map(|plugin| plugin.publisher.id.as_str());
    if let Some(older) = now.older(outside, &policy, &id, publisher).map_err(one)? {
        return Err(one(format!(
            "pull request {older} became the plugin's active submission during the checks"
        )));
    }

    // Everything in it was checked: no line of it is the author's text.
    let message = format!(
        "Approve {id} {version}\n\n\
         Pull request: {}\nHead: {}\nCandidate: {}\nApproved by: GitHub account {approver}\n\
         Authorization: {}\nRun: {}\n",
        pull.number,
        pull.head,
        approval.candidate,
        request.authorization.text(),
        request.run
    );
    Ok(Approved { files, message })
}

/// The run of the approval workflow, and with it who approves.
fn started(outside: &dyn Outside, request: &Request, pull: &Pull) -> Result<Run, String> {
    let github = GitHub {
        outside,
        name: &request.repository,
    };
    let run: Run = github
        .json(&format!("/actions/runs/{}", request.run))
        .map_err(|e| format!("could not read the approval's run: {e:?}"))?;
    if run.event != "workflow_dispatch" || run.path != WORKFLOW {
        return Err("this run is not of the approval workflow".into());
    }
    // Somebody else can run it again.
    if run.run_attempt != 1 || run.actor.id != run.triggering_actor.id {
        return Err("an approval cannot be run again: start a new one".into());
    }
    if run.head_sha != pull.base {
        return Err("the registry changed since the approval was started".into());
    }
    Ok(run)
}

/// Whether `approver` may approve what `authors` made. There is no other
/// way around a review than the owner's own, which says that there was none.
fn authorize(
    policy: &Policy,
    authorization: Authorization,
    approver: u64,
    authors: &[u64],
) -> Result<(), String> {
    let owner = approver == policy.owner;
    if !owner && !policy.maintainers.contains(&approver) {
        return Err(format!("GitHub account {approver} is not a maintainer"));
    }
    let own = authors.contains(&approver);
    match (authorization, own) {
        (Authorization::IndependentReview, false) => Ok(()),
        (Authorization::IndependentReview, true) => Err(format!(
            "GitHub account {approver} submitted, pushed or publishes this candidate and cannot \
             review it independently"
        )),
        (Authorization::Owner, _) if !owner => {
            Err("only the owner can authorize without an independent review".into())
        }
        (Authorization::Owner, false) => {
            Err("this is not the owner's own candidate: approve it as an independent review".into())
        }
        (Authorization::Owner, true) => Ok(()),
    }
}

/// The submitted files as they were checked, with the release approved.
fn submitted_files(
    submitted: &Path,
    approval: &Approval,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let release = format!("plugins/{}/releases/{}.json", approval.id, approval.version);
    let mut files = BTreeMap::new();
    for Change { path, sha256 } in &approval.files {
        let mut bytes = read::file(&submitted.join(path), MAX_BANNER_BYTES)
            .map_err(|e| format!("{path}: {e}"))?;
        if Some(deckly_catalog::sha256(&bytes)) != *sha256 {
            return Err(format!("{path}: changed during the checks"));
        }
        if *path == release {
            bytes = with_review(&bytes, Review::Approved)
                .ok_or_else(|| format!("{path}: write \"review\": \"pending\" plainly"))?;
        }
        files.insert(path.clone(), bytes);
    }
    Ok(files)
}

fn save(root: &Path, path: &str, bytes: &[u8]) -> Result<(), String> {
    let place = root.join(path);
    place
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&place, bytes))
        .map_err(|e| format!("{path}: {e}"))
}

/// Copies a folder that `load` accepted: it has only files and folders.
fn copy(from: &Path, to: &Path, depth: usize) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", from.display());
    fs::create_dir_all(to).map_err(fail)?;
    for path in read::entries(from, usize::MAX)? {
        let Some(name) = path.file_name() else {
            continue;
        };
        let kind = fs::symlink_metadata(&path).map_err(fail)?;
        if kind.is_file() {
            fs::copy(&path, to.join(name)).map_err(fail)?;
        } else if kind.is_dir() && depth < 4 {
            copy(&path, &to.join(name), depth + 1)?;
        } else {
            return Err(format!("{}: is not a regular file", path.display()));
        }
    }
    Ok(())
}

/// Writes the files to `<out>/files` and the commit's message to
/// `<out>/message`. `out` must not exist.
pub fn write_approved(approved: &Approved, out: &Path) -> Result<(), String> {
    fs::create_dir(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for (path, bytes) in &approved.files {
        save(&out.join("files"), path, bytes)?;
    }
    save(out, "message", approved.message.as_bytes())
}
