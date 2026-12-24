//! Holds the workflow that posts the report to its rules.
#![allow(clippy::unwrap_used)]

use deckly_registry::submission::MARKER;

const WORKFLOW: &str = include_str!("../../../.github/workflows/check-submission.yml");

#[test]
fn submitted_files_and_the_write_token_stay_apart() {
    // Without the comments, which talk about what is not done.
    let lines = WORKFLOW.lines().filter(|l| !l.trim().starts_with('#'));
    let text = lines.collect::<Vec<_>>().join("\n");
    let (head, jobs) = text.split_once("\njobs:\n").unwrap();
    let (check, comment) = jobs.split_once("\n  comment:\n").unwrap();

    // Started by hand, from the default branch, with no rights by default.
    assert!(head.contains("workflow_dispatch:") && head.contains("permissions: {}"));
    assert!(!text.contains("pull_request") && !text.contains("workflow_run"));
    assert!(!text.contains("secrets."));

    // The job that reads the submission cannot write.
    assert!(!check.contains("write"));
    let checkouts = check.matches("actions/checkout@").count();
    assert_eq!(
        check.matches("persist-credentials: false").count(),
        checkouts
    );
    // Nothing runs inside the submission.
    assert!(!check.contains("working-directory: submission"));
    assert!(!check.contains("cd submission"));

    // The job that writes gets the report and nothing else.
    assert_eq!(comment.matches(": write").count(), 1);
    for word in ["checkout", "cargo", "deckly-registry", "submission.outputs"] {
        assert!(!comment.contains(word), "{word}");
    }
    assert!(comment.contains(MARKER));

    // Inputs reach a shell only through the environment.
    for script in text.split("run: |").skip(1) {
        let script = script.split("\n      - ").next().unwrap();
        assert!(!script.contains("${{"), "{script}");
    }
    for action in text.split("uses: ").skip(1) {
        let commit = action.split_once('@').unwrap().1;
        let commit = commit.split_whitespace().next().unwrap();
        assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}
