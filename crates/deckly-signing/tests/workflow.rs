//! Holds the publishing workflow to its rules: who has the key, who may
//! write, and in which order.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

const WORKFLOW: &str = include_str!("../../../.github/workflows/publish-catalog.yml");
const JOBS: [&str; 6] = ["generate", "sign", "check", "record", "deploy", "verify"];

/// The head and the jobs, without the comments.
fn parts() -> (String, Vec<String>) {
    let lines = WORKFLOW.lines().filter(|l| !l.trim().starts_with('#'));
    let text = lines.collect::<Vec<_>>().join("\n");
    let (head, mut rest) = text.split_once("\njobs:\n").unwrap();
    let mut jobs = Vec::new();
    for next in JOBS[1..].iter().map(|job| format!("\n  {job}:\n")) {
        let (job, after) = rest.split_once(&next).unwrap();
        jobs.push(job.to_owned());
        rest = after;
    }
    jobs.push(rest.to_owned());
    // No job that the list above does not have.
    let names = text.split_once("\njobs:\n").unwrap().1.lines();
    let names = names.filter(|l| l.starts_with("  ") && !l.starts_with("   ") && l.len() > 2);
    assert_eq!(names.count(), JOBS.len());
    (head.to_owned(), jobs)
}

#[test]
fn it_starts_by_hand_on_the_default_branch_one_at_a_time() {
    let (head, jobs) = parts();
    assert!(head.contains("workflow_dispatch:") && head.contains("permissions: {}"));
    for trigger in ["pull_request", "workflow_run", "schedule:", "push:"] {
        assert!(!head.contains(trigger), "{trigger}");
    }
    assert!(head.contains("group: publish-catalog\n  cancel-in-progress: false"));
    assert!(jobs[0].contains("if: github.ref_name == github.event.repository.default_branch"));
    // Each job needs the one before, and none runs after a failure.
    for (n, job) in jobs.iter().enumerate().skip(1) {
        let before = JOBS[n - 1];
        let needs = job.lines().find(|l| l.starts_with("    needs:")).unwrap();
        assert!(needs.contains(before), "{} needs {before}", JOBS[n]);
        for word in ["always()", "cancelled()", "failure()", "continue-on-error"] {
            assert!(!job.contains(word), "{word}");
        }
        // `if:` would replace the rule that all needed jobs succeeded.
        assert!(!job.contains("\n    if:"));
    }
}

#[test]
fn actions_are_pinned_and_inputs_reach_no_shell() {
    let (head, jobs) = parts();
    let all = format!("{head}\n{}", jobs.join("\n"));
    for script in all.split("run: |").skip(1) {
        let script = script.split("\n      - ").next().unwrap();
        let script = script.split("\n        working-directory:").next().unwrap();
        assert!(!script.contains("${{"), "{script}");
        assert!(!script.contains("set -x") && !script.contains("--force\n"));
    }
    for action in all.split("uses: ").skip(1) {
        let commit = action.split_once('@').unwrap().1;
        let commit = commit.split_whitespace().next().unwrap();
        assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}

#[test]
fn only_one_step_has_the_key_and_it_builds_nothing() {
    let (head, jobs) = parts();
    assert!(!head.contains("secrets."));
    for (name, job) in JOBS.iter().zip(&jobs) {
        let keys = job.matches("secrets.").count();
        assert_eq!(keys, usize::from(*name == "sign"), "{name}");
        // Only the job with the key signs.
        assert_eq!(job.contains("deckly-sign sign "), *name == "sign", "{name}");
        assert_eq!(job.contains("cargo "), *name == "generate", "{name}");
        // No tool with test keys is ever built here.
        assert!(!job.contains("test-trust") && !job.contains("--all-features"));
    }
    let sign = &jobs[1];
    assert!(sign.contains("environment: catalog-signing"));
    assert!(sign.contains("DECKLY_SIGNING_KEY: ${{ secrets.CATALOG_SIGNING_KEY }}"));
    assert!(sign.contains("if [ -z \"$DECKLY_SIGNING_KEY\" ]"));
    for word in ["checkout@", "curl", "--key", "echo \"$DECKLY"] {
        assert!(!sign.contains(word), "{word}");
    }
    // The key is there for its step only, not for the job's other actions.
    let step = sign.split("- name: Sign").nth(1).unwrap();
    assert!(step.contains("secrets."));
}

#[test]
fn each_job_may_do_only_its_own_work() {
    let (_, jobs) = parts();
    let allowed: [&[&str]; 6] = [
        &["contents: read"],
        &[],
        &[],
        &["contents: write"],
        &["pages: write", "id-token: write"],
        &[],
    ];
    for ((name, job), allowed) in JOBS.iter().zip(&jobs).zip(allowed) {
        let block = job.split_once("    permissions:").unwrap().1;
        let found: Vec<_> = block
            .lines()
            .skip(1)
            .take_while(|l| l.starts_with("      "))
            .map(str::trim)
            .collect();
        assert_eq!(found, allowed, "{name}");
        assert_eq!(block.starts_with(" {}"), allowed.is_empty(), "{name}");
    }
    assert!(jobs[0].contains("persist-credentials: false"));
}

#[test]
fn a_site_is_checked_before_it_is_deployed_and_the_host_after() {
    let (_, jobs) = parts();
    let [generate, _, check, record, deploy, verify] = jobs.as_slice() else {
        panic!("not six jobs");
    };
    // Stops before anything is built when the owner has set up nothing.
    let set_up = generate.find("Publishing is not set up").unwrap();
    assert!(set_up < generate.find("cargo build").unwrap());
    assert!(generate.contains("deckly-sign check registry/trust --pinned"));
    assert!(generate.contains("previous=(--previous last-good/catalog.json)"));
    // The checks come before the uploads that the next jobs use.
    let at = |text: &str| check.find(text).unwrap();
    assert!(at("deckly-registry publish") < at("deckly-sign verify"));
    assert!(at("deckly-sign verify") < at("upload-artifact"));
    assert!(at("upload-artifact") < at("upload-pages-artifact"));
    // The record goes on from the site that was read, and is never forced.
    assert!(record.contains("BASE: ${{ needs.generate.outputs.base }}"));
    assert!(record.contains("git push origin \"$commit:refs/heads/$SITE_BRANCH\""));
    let deployment = deploy.find("actions/deploy-pages@").unwrap();
    assert!(deploy.find("A newer site was recorded").unwrap() < deployment);
    assert!(verify.contains("--deployed site") && verify.contains("--wait 25"));
}
