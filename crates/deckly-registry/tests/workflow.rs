//! Holds the workflows about submissions to their rules.
#![allow(clippy::unwrap_used)]

use deckly_registry::Authorization;
use deckly_registry::submission::{MARKER, WORKFLOW};

const CHECK: &str = include_str!("../../../.github/workflows/check-submission.yml");
const APPROVE: &str = include_str!("../../../.github/workflows/approve-submission.yml");

/// The head and the two jobs, without the comments, which talk about what
/// is not done.
fn parts(workflow: &str, second: &str) -> [String; 3] {
    let lines = workflow.lines().filter(|l| !l.trim().starts_with('#'));
    let text = lines.collect::<Vec<_>>().join("\n");

    // Inputs reach a shell only through the environment.
    for script in text.split("run: |").skip(1) {
        let script = script.split("\n      - ").next().unwrap();
        let script = script.split("\n        working-directory:").next().unwrap();
        assert!(!script.contains("${{"), "{script}");
    }
    for action in text.split("uses: ").skip(1) {
        let commit = action.split_once('@').unwrap().1;
        let commit = commit.split_whitespace().next().unwrap();
        assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    let (head, jobs) = text.split_once("\njobs:\n").unwrap();
    let (first, second) = jobs.split_once(&format!("\n  {second}:\n")).unwrap();
    // Started by hand, from the default branch, with no rights by default.
    assert!(head.contains("workflow_dispatch:") && head.contains("permissions: {}"));
    for trigger in ["pull_request", "workflow_run", "schedule:", "push:"] {
        assert!(!head.contains(trigger), "{trigger}");
    }
    assert!(first.contains("if: github.ref_name == github.event.repository.default_branch"));

    // The job that reads the submission cannot write and has no secret.
    assert!(!first.contains("write") && !first.contains("secrets."));
    let checkouts = first.matches("actions/checkout@").count();
    assert_eq!(
        first.matches("persist-credentials: false").count(),
        checkouts
    );
    // Nothing runs inside the submission.
    assert!(!first.contains("working-directory: submission"));
    assert!(!first.contains("cd submission"));
    // The job that writes gets the result and nothing else.
    for word in ["cargo", "deckly-registry", "submission.outputs"] {
        assert!(!second.contains(word), "{word}");
    }
    [head.to_owned(), first.to_owned(), second.to_owned()]
}

#[test]
fn submitted_files_and_the_write_token_stay_apart() {
    let [_, check, comment] = parts(CHECK, "comment");
    assert!(check.contains("--pull-request \"$GITHUB_REPOSITORY\" \"$PULL_REQUEST\""));
    assert_eq!(comment.matches(": write").count(), 1);
    assert!(!comment.contains("checkout") && !comment.contains("secrets."));
    assert!(comment.contains(MARKER));
}

#[test]
fn only_the_result_of_a_new_check_is_written() {
    assert!(WORKFLOW.ends_with("/approve-submission.yml"));
    let [head, authorize, write] = parts(APPROVE, "write");
    // Both kinds, exactly as the tool and the record call them.
    let options = [Authorization::IndependentReview, Authorization::Owner];
    for option in options.map(Authorization::text) {
        assert!(
            head.contains(&format!("          - {option}\n")),
            "{option}"
        );
    }
    assert!(head.contains("default: independent review"));
    // One of the owner's own goes through another protected environment.
    assert!(authorize.contains(
        "environment: ${{ inputs.authorization == 'independent review' && 'release-approval' || \
         'owner-authorization' }}"
    ));
    assert!(authorize.contains("deckly-registry approve"));

    // The key is in an environment of its own, and the token cannot write.
    assert!(write.contains("needs: authorize") && write.contains("environment: registry-write"));
    assert!(!write.contains(": write") && !write.contains("always()"));
    assert_eq!(write.matches("actions/checkout@").count(), 1);
    assert!(write.contains("ref: ${{ github.sha }}"));
    assert!(!write.contains("--force") && !write.contains("\"+"));
}
