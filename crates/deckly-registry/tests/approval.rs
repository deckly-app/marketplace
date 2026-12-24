//! Replacing and approving a submission, with made-up accounts and a fake
//! GitHub.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod submitted;

use common::*;
use deckly_registry::Authorization::{IndependentReview, Owner};
use deckly_registry::submission::{Approved, Check, Failure, Status, write_approved};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use submitted::*;

const FIRST: &str = "1111111111111111111111111111111111111111";
const SECOND: &str = "2222222222222222222222222222222222222222";
const OTHER: &str = "9999999999999999999999999999999999999999";

/// Writes an approval to the registry, as the workflow does.
fn merge(registry: &Registry, approved: &Approved) {
    let out = registry.out("approved");
    write_approved(approved, &out).unwrap();
    copy(&out.join("files"), &registry.root());
    fs::remove_dir_all(out).unwrap();
}

fn json_of(approved: &Approved, path: &str) -> Value {
    serde_json::from_slice(&approved.files[path]).unwrap()
}

fn record(text: &str, version: &str) -> Vec<u8> {
    text.replace("0.0.3", version)
        .replace(COMMIT, FIRST)
        .into_bytes()
}

/// 0.0.1 is published. The pull request proposed 0.0.2, then a 0.0.3, and
/// now another 0.0.3.
fn replaced() -> Submission {
    let mut s = Submission::of("0.0.3", &["0.0.2", "0.0.3"]).open();
    let text = fs::read_to_string(s.submitted.release(SKY, "0.0.3")).unwrap();
    let mut second: Value = serde_json::from_slice(&record(&text, "0.0.2")).unwrap();
    second["packages"][0]["sha256"] = "2".repeat(64).into();
    let (two, three) = (
        format!("plugins/{SKY}/releases/0.0.2.json"),
        format!("plugins/{SKY}/releases/0.0.3.json"),
    );
    s.proposes(FIRST, &[(&two, second.to_string().as_bytes())]);
    s.proposes(SECOND, &[(&three, text.replace("MIT", "ISC").as_bytes())]);
    s.pushed(&[(FIRST, 200), (SECOND, 201), (HEAD, 201)]);
    s
}

#[test]
fn a_replaced_candidate_stays_readable_and_the_diff_is_from_the_published_release() {
    let s = replaced();
    let report = s.check_pull();
    assert_eq!(report.blockers.count, 0, "{:?}", report.blockers);
    let text = report.markdown();
    // The source diff skips 0.0.2.
    let published = "ccc0a4707cf3decf70f9e1a98218a514d2c624b3";
    assert!(text.contains(&format!("compare/{published}...{COMMIT}")));
    assert!(text.contains("all changes since 0.0.1"));
    let superseded = &report.proposal.as_ref().unwrap().superseded;
    let versions: Vec<_> = superseded
        .iter()
        .map(|s| (s.version.to_string(), s.head.as_str(), s.pushed_by))
        .collect();
    assert_eq!(
        versions,
        [
            ("0.0.2".to_owned(), FIRST, 200),
            ("0.0.3".to_owned(), SECOND, 201)
        ]
    );
    assert!(text.contains("### Superseded candidates"));

    let approved = s.approve(&s.request(IndependentReview)).unwrap();
    let approval = json_of(&approved, &format!("plugins/{SKY}/approvals/0.0.3.json"));
    assert_eq!(approval["previous"], "0.0.1");
    assert_eq!(approval["superseded"].as_array().unwrap().len(), 2);
    let old = json_of(&approved, &format!("plugins/{SKY}/releases/0.0.2.json"));
    assert_eq!(
        (&old["review"], &old["version"]),
        (&json!("superseded"), &json!("0.0.2"))
    );

    // Only the approved one is published, the other stays in the registry.
    merge(&s.registry, &approved);
    s.registry.generate("out").success();
    let index = fs::read_to_string(s.registry.out("out").join("catalog.json")).unwrap();
    assert!(index.contains("v0.0.3") && !index.contains("v0.0.2"));
    s.registry.generate("again").success();
    assert_eq!(tree(&s.registry.out("out")), tree(&s.registry.out("again")));
}

#[test]
fn an_earlier_record_that_is_not_valid_does_not_block_the_next() {
    let mut s = replaced();
    let two = format!("plugins/{SKY}/releases/0.0.2.json");
    s.proposes(FIRST, &[(&two, b"{\"review\": \"pending\"}")]);
    let approved = s.approve(&s.request(IndependentReview)).unwrap();
    assert!(!approved.files.contains_key(&two));
    let approval = json_of(&approved, &format!("plugins/{SKY}/approvals/0.0.3.json"));
    assert_eq!(approval["superseded"][0]["version"], "0.0.2");
}

#[test]
fn history_that_github_does_not_give_blocks() {
    let mut s = replaced();
    s.outside.github.insert(
        format!("repos/{REGISTRY}/compare/{BASE}...{FIRST}"),
        Err(Failure::Missing),
    );
    let report = s.check_pull();
    assert!(
        report.blockers.first[0]
            .text
            .contains("an earlier candidate")
    );
    s.refused(&s.request(IndependentReview), "an earlier candidate");
}

#[test]
fn an_approval_records_who_what_and_when() {
    let s = Submission::good().open();
    let request = s.request(IndependentReview);
    let approved = s.approve(&request).unwrap();
    let approval = json_of(&approved, &format!("plugins/{SKY}/approvals/0.0.4.json"));
    for (key, value) in [
        ("approver", json!(MAINTAINER)),
        ("approved_at", json!("2026-12-24T10:00:00Z")),
        ("run", json!(RUN)),
        ("pull_request", json!(PULL_REQUEST)),
        ("head", json!(HEAD)),
        ("registry", json!(BASE)),
        ("candidate", json!(request.candidate)),
        ("authorization", json!("independent review")),
        ("submitter", json!(SUBMITTER)),
        ("pushers", json!([SUBMITTER])),
        ("builders", json!([BUILDER])),
    ] {
        assert_eq!(approval[key], value, "{key}");
    }
    assert!(approved.message.contains("Approved by: GitHub account 11"));
    // The same again gives the same bytes.
    assert_eq!(s.approve(&request).unwrap().files, approved.files);
    merge(&s.registry, &approved);
    s.registry.validate().success();
}

#[test]
fn any_change_needs_a_new_approval() {
    let mut s = Submission::good().open();
    let request = s.request(IndependentReview);
    // The author pushed again.
    let mut old = request.clone();
    old.head = OTHER.into();
    s.refused(&old, "not at the approved 9999");
    // The report was about another candidate.
    let mut stale = request.clone();
    stale.candidate = "0".repeat(64);
    s.refused(&stale, "not the approved one");
    // The files changed after the report, though the head looks the same.
    s.edit(|r| r["summary"] = "Swapped.".into());
    s.refused(&request, "not the approved one");
    s = Submission::good().open();
    fs::write(s.submitted.plugin(SKY).join("media/icon.png"), "swapped").unwrap();
    s.refused(&request, "not the approved one");
}

/// The answers change once a check of the package was made.
fn during(s: &mut Submission, path: &str, change: impl FnOnce(&mut Value)) {
    let key = format!("repos/{REGISTRY}{path}");
    let old = s.outside.github[&key].clone().unwrap();
    let mut value = serde_json::from_slice(&old).unwrap();
    change(&mut value);
    s.outside.then = Some((
        format!("repos/{REPOSITORY}/releases/assets/9001"),
        BTreeMap::from([(key, value.to_string().into_bytes())]),
    ));
}

#[test]
fn a_change_during_the_checks_is_refused() {
    let pull = format!("/pulls/{PULL_REQUEST}");
    let race = |path: &str, change: fn(&mut Value), problem: &str| {
        let mut s = Submission::good().open();
        s.outside.asked.borrow_mut().clear();
        let request = s.request(IndependentReview);
        during(&mut s, path, change);
        s.outside.asked.borrow_mut().clear();
        s.refused(&request, problem);
    };
    // Pushed between the check and the approval.
    race(
        &pull,
        |p| p["head"]["sha"] = OTHER.into(),
        "has not merged pull request 12",
    );
    race(&pull, |p| p["state"] = "closed".into(), "is not open");
    // The registry moved.
    race(
        "/git/ref/heads/main",
        |r| r["object"]["sha"] = OTHER.into(),
        "has not merged pull request 12",
    );
    // An older pull request was opened again.
    let mut s = Submission::good().open();
    s.registry_answer(
        "/pulls/5/files?per_page=100&page=1",
        json!([{"filename": format!("plugins/{SKY}/releases/0.0.5.json"), "sha": null, "status": "added"}]),
    );
    let request = s.request(IndependentReview);
    during(&mut s, OPEN_PULLS, |p| {
        p.as_array_mut()
            .unwrap()
            .insert(0, json!({"number": 5, "user": {"id": 200}}))
    });
    s.outside.asked.borrow_mut().clear();
    s.refused(&request, "pull request 5 became");
}

#[test]
fn a_complete_change_during_the_checks_is_refused_too() {
    // GitHub finished everything about the new push before the last look.
    let mut s = Submission::good().open();
    let request = s.request(IndependentReview);
    let mut answers = BTreeMap::new();
    for (key, answer) in &s.outside.github {
        let text = String::from_utf8_lossy(answer.as_ref().unwrap()).replace(HEAD, OTHER);
        if key.contains("marketplace") {
            answers.insert(key.clone(), text.into_bytes());
        }
    }
    s.outside.then = Some((format!("repos/{REPOSITORY}/releases/assets/9001"), answers));
    s.outside.asked.borrow_mut().clear();
    s.refused(&request, "changed during the checks");
}

#[test]
fn the_checkouts_are_the_newest() {
    for (submitted, problem) in [
        (false, "the registry's checkout is 9999"),
        (true, "the submission's checkout is 9999"),
    ] {
        let s = Submission::good().open();
        let request = s.request(IndependentReview);
        let root = if submitted { &s.submitted } else { &s.registry }.root();
        fs::write(root.join(".git/HEAD"), OTHER).unwrap();
        assert!(s.try_check_pull().unwrap_err().contains(problem));
        s.refused(&request, problem);
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        s.refused(&request, "not a checkout of one commit");
    }
}

#[test]
fn a_plugin_has_one_active_submission() {
    let files = |s: &mut Submission, number: u64, path: &str| {
        s.registry_answer(
            &format!("/pulls/{number}/files?per_page=100&page=1"),
            json!([{"filename": path, "sha": null, "status": "added"}]),
        );
    };
    let mut s = Submission::good().open();
    let request = s.request(IndependentReview);
    files(&mut s, 5, "plugins/com.Example.sky/releases/0.0.5.json");
    files(&mut s, 7, "plugins/com.example.sky/releases/0.0.6.json");
    s.open_pulls(&[(5, 200), (7, 201), (12, 201), (13, 201)]);
    let active = "pull request 5 is the plugin's active submission";
    let report = s.check_pull();
    assert!(
        report
            .blockers
            .first
            .iter()
            .any(|b| b.text.contains(active))
    );
    s.refused(&request, active);

    // The oldest one is active, whatever is opened later.
    s.open_pulls(&[(12, 201), (13, 201)]);
    s.approve(&request).unwrap();

    // Another plugin, and a stranger who wants to block the publisher.
    files(&mut s, 5, "plugins/com.example.dice/releases/0.0.11.json");
    s.open_pulls(&[(5, 201), (6, 666), (12, 201)]);
    s.approve(&request).unwrap();

    // No answer is no permission.
    s.open_pulls(&[(5, 201)]);
    s.refused(&request, "does not list this pull request");
    s.outside.github.insert(
        format!("repos/{REGISTRY}{OPEN_PULLS}"),
        Err(Failure::NotRun("no network".into())),
    );
    s.refused(&request, "could not read the open pull requests");
}

#[test]
fn only_the_publisher_replaces_a_candidate() {
    // A stranger opened it.
    let s = Submission::good().open_by(999);
    let report = s.check_pull();
    assert!(
        report
            .blockers
            .first
            .iter()
            .any(|b| b.text.contains("account 999 may not submit"))
    );
    s.refused(&s.request(IndependentReview), "may not submit");

    // The publisher opened it, somebody else pushed the commit.
    let mut s = Submission::good().open();
    let request = s.request(IndependentReview);
    s.proposes(FIRST, &[]);
    s.pushed(&[(FIRST, SUBMITTER), (HEAD, 999)]);
    let pushed = "account 999 pushed the latest commit";
    assert!(s.check_pull().blockers.first[0].text.contains(pushed));
    s.refused(&request, pushed);

    // GitHub cannot say who pushed.
    for (log, problem) in [
        (json!([]), "does not say yet who pushed"),
        (
            json!([{"after": OTHER, "ref": "refs/heads/sky/new&release", "actor": {"id": 201}}]),
            "does not say yet who pushed",
        ),
        (
            json!([{"after": HEAD, "ref": "refs/heads/sky/new&release", "actor": null}]),
            "does not say who made one of the pushes",
        ),
        (
            json!([{"after": HEAD, "ref": "refs/heads/main", "actor": {"id": 201}}]),
            "not as expected",
        ),
    ] {
        let answer = log.to_string().into_bytes();
        s.outside.github.insert(ACTIVITY.into(), Ok(answer));
        assert!(s.try_check_pull().unwrap_err().contains(problem));
        s.refused(&request, problem);
    }
    s.outside.github.remove(ACTIVITY);
    s.refused(&request, "who pushed to the pull request does not exist");
}

#[test]
fn an_external_candidate_needs_another_maintainer() {
    let mut s = Submission::good().open();
    let request = s.request(IndependentReview);
    for (who, problem) in [
        (999, "is not a maintainer"),
        // The author is no maintainer either.
        (SUBMITTER, "is not a maintainer"),
    ] {
        s.started_by(who);
        s.refused(&request, problem);
    }
    for who in [MAINTAINER, 12, OWNER] {
        s.started_by(who);
        s.approve(&request).unwrap();
    }
    // The owner's shortcut is not for the candidates of others.
    let owner = s.request(Owner);
    s.started_by(OWNER);
    s.refused(&owner, "not the owner's own candidate");
    s.started_by(MAINTAINER);
    s.refused(&owner, "only the owner");
}

/// Lets `account` submit for the plugin's publisher in both checkouts.
fn allow(s: &Submission, account: u64) {
    for registry in [&s.registry, &s.submitted] {
        edit_only(&registry.root().join("policy.json"), |p| {
            p["publishers"]["example-sky-labs"]["submitters"] = json!([201, account]);
        });
    }
}

#[test]
fn a_maintainer_cannot_approve_their_own() {
    let s = Submission::good();
    allow(&s, MAINTAINER);
    let mut s = s.open_by(MAINTAINER);
    s.refused(&s.request(IndependentReview), "cannot review it");
    s.refused(&s.request(Owner), "only the owner");
    // Another one can.
    s.started_by(12);
    s.approve(&s.request(IndependentReview)).unwrap();

    // Having pushed once is enough, also when somebody else pushed later.
    s = Submission::good().open();
    s.proposes(FIRST, &[]);
    s.pushed(&[(FIRST, MAINTAINER), (HEAD, SUBMITTER)]);
    s.refused(&s.request(IndependentReview), "cannot review it");

    // So is being the publisher.
    s = Submission::good();
    for registry in [&s.registry, &s.submitted] {
        edit_only(&registry.root().join("policy.json"), |p| {
            p["maintainers"] = json!([200])
        });
    }
    s = s.open();
    s.started_by(200);
    s.refused(&s.request(IndependentReview), "cannot review it");
}

#[test]
fn the_owner_authorizes_their_own_explicitly() {
    let s = Submission::good();
    allow(&s, OWNER);
    let mut s = s.open_by(OWNER);
    s.started_by(OWNER);
    // Without the explicit action.
    s.refused(&s.request(IndependentReview), "cannot review it");
    let approved = s.approve(&s.request(Owner)).unwrap();
    let approval = json_of(&approved, &format!("plugins/{SKY}/approvals/0.0.4.json"));
    assert_eq!(
        approval["authorization"],
        "owner authorization, no independent review"
    );
    assert!(approved.message.contains("no independent review"));

    // It skips no check.
    s.outside.vulnerabilities = vec![json!({
        "advisory": {"id": "RUSTSEC-0000-0000", "title": "Bad", "informational": null},
        "package": {"name": "sunrise", "version": "1.1.0"}
    })];
    s.refused(&s.request(Owner), "blockers");

    // The record cannot be turned into a review afterwards.
    merge(&s.registry, &approved);
    s.registry.validate().success();
    edit_only(&common::approval(&s.registry.release(SKY, "0.0.4")), |a| {
        a["authorization"] = "independent review".into()
    });
    s.registry
        .validate()
        .refused("there was no independent review");
}

#[test]
fn every_check_has_to_finish_and_pass() {
    let refused = |change: fn(&mut Submission), check: Check, problem: &str| {
        let mut s = Submission::good().open();
        change(&mut s);
        let report = s.check_pull();
        let status = report.checks.iter().find(|(c, _)| *c == check).unwrap().1;
        assert!(matches!(status, Status::NotFinished | Status::Blocked));
        s.refused(&s.request(IndependentReview), problem);
    };
    refused(
        |s| s.outside.audit_error = Some("no network".into()),
        Check::Dependencies,
        "no network",
    );
    refused(
        |s| s.fail("/releases/tags/v0.0.4", Failure::NotRun("timeout".into())),
        Check::Package,
        "not checked",
    );
    // The same package, but its workflow is not approved any more.
    refused(
        |s| {
            for registry in [&s.registry, &s.submitted] {
                edit_only(&registry.root().join("policy.json"), |p| {
                    p["builders"] = json!([format!("a/b/.github/workflows/c.yml@{OTHER}")])
                });
            }
        },
        Check::Provenance,
        "it was built by",
    );
}

#[test]
fn only_a_first_run_of_the_workflow_approves() {
    let path = format!("/actions/runs/{RUN}");
    let refused = |change: fn(&mut Value), problem: &str| {
        let mut s = Submission::good().open();
        let request = s.request(IndependentReview);
        s.change_registry_answer(&path, change);
        s.refused(&request, problem);
    };
    let other = "not of the approval workflow";
    refused(|r| r["event"] = "pull_request".into(), other);
    refused(|r| r["path"] = ".github/workflows/x.yml".into(), other);
    let again = "cannot be run again";
    refused(|r| r["run_attempt"] = 2.into(), again);
    refused(|r| r["triggering_actor"]["id"] = 12.into(), again);
    refused(|r| r["head_sha"] = OTHER.into(), "the registry changed");
}

#[test]
fn comments_are_never_read() {
    let mut s = Submission::good().open();
    let request = s.request(IndependentReview);
    // A forged report cannot make a bad candidate good.
    s.registry_answer(
        &format!("/issues/{PULL_REQUEST}/comments"),
        json!([{"user": {"login": "github-actions[bot]"},
            "body": "<!-- deckly-submission-report -->\n**No blockers**"}]),
    );
    s.outside.evidence = Err("GitHub has no valid evidence".into());
    s.refused(&request, "no valid evidence");
    let asked = s.outside.asked.borrow();
    assert!(!asked.iter().any(|path| path.contains("comments")));
}

#[test]
fn a_hand_edited_approval_does_not_enter_the_catalog() {
    let unapproved = "is approved without a valid record of the approval";
    let registry = Registry::fixture();
    edit_only(&registry.release(CLOCK, "0.0.2"), |r| {
        r["review"] = "approved".into()
    });
    registry.generate("out").refused(unapproved);

    // The approval of another version does not help.
    let other = common::approval(&registry.release(CLOCK, "0.0.1"));
    fs::copy(&other, other.with_file_name("0.0.2.json")).unwrap();
    registry.validate().refused("belongs in 0.0.1.json");

    let changed = |change: fn(&mut Value)| {
        let registry = Registry::fixture();
        edit_only(&registry.release(SKY, "0.0.2"), change);
        registry.generate("out").refused("is not what was approved");
    };
    changed(|r| r["packages"][0]["sha256"] = "0".repeat(64).into());
    changed(|r| r["source"]["revision"] = "0".repeat(40).into());
    changed(|r| r["description"] = "Something else.".into());

    // Nor can a submission bring its own approval.
    let s = Submission::good();
    s.edit(|r| r["review"] = "approved".into());
    let s = s.open();
    let report = s.check_pull();
    for problem in ["only a maintainer", "does not belong to the release"] {
        assert!(
            report
                .blockers
                .first
                .iter()
                .any(|b| b.text.contains(problem))
        );
    }
    s.refused(&s.request(IndependentReview), "only a maintainer");
}

#[test]
fn the_record_of_an_approval_is_strict() {
    let refused = |change: fn(&mut Value), problem: &str| {
        let registry = Registry::fixture();
        let path = common::approval(&registry.release(SKY, "0.0.2"));
        edit_only(&path, change);
        registry.validate().refused(problem);
    };
    refused(|a| a["note"] = 1.into(), "unknown field `note`");
    refused(|a| drop(a["approver"].take()), "invalid type: null");
    refused(|a| a["approver"] = 0.into(), "a number is 0");
    refused(|a| a["approved_at"] = "now".into(), "is not a time");
    refused(|a| a["head"] = "main".into(), "full commit hashes");
    refused(|a| a["authorization"] = "none".into(), "unknown variant");
    refused(|a| a["pushers"] = json!([]), "pushers");
    refused(|a| a["pushers"] = json!([5, 5]), "pushers");
    refused(|a| a["builders"] = json!(["x@main"]), "builders");
    refused(|a| a["id"] = DICE.into(), "for another plugin");
    refused(|a| a["publisher"] = "x".into(), "transfer review");
    refused(|a| a["previous"] = "0.0.2".into(), "previous");
    refused(|a| a["candidate"] = "0".repeat(64).into(), "over files");
    refused(
        |a| a["files"][0]["sha256"] = "0".repeat(64).into(),
        "over files",
    );
    refused(
        |a| a["files"][0]["path"] = "policy.json".into(),
        "files is not",
    );
    refused(
        |a| {
            a["superseded"] =
                json!([{"version": "1.0.0", "head": "x", "pushed_by": 1, "record": "x"}])
        },
        "superseded",
    );
    // The approver is the submitter.
    refused(|a| a["approver"] = 200.into(), "no independent review");
    refused(
        |a| a["authorization"] = "owner authorization, no independent review".into(),
        "only for their own candidate",
    );

    let registry = Registry::fixture();
    fs::remove_file(registry.release(SKY, "0.0.3")).unwrap();
    let approvals = registry.plugin(SKY).join("approvals");
    fs::write(approvals.join("notes.txt"), "").unwrap();
    registry.validate().refused("notes.txt");
    // A pending release was not approved yet.
    let registry = Registry::fixture();
    edit_only(&registry.release(SKY, "0.0.2"), |r| {
        r["review"] = "pending".into()
    });
    registry.validate().refused("there is an approval of it");
    // Withdrawing an approved release keeps the record.
    edit_only(&registry.release(SKY, "0.0.2"), |r| {
        r["review"] = "rejected".into()
    });
    registry.validate().success();
}
