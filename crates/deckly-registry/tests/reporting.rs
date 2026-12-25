//! Holds the ways to report something to their rules.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

const PRIVATE: &str = "https://github.com/deckly-app/marketplace/security/advisories/new";

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(path)).unwrap()
}

#[test]
fn bugs_complaints_and_security_reports_have_different_ways() {
    let choice = read(".github/ISSUE_TEMPLATE/config.yml");
    assert!(choice.contains("blank_issues_enabled: false"));
    let links: Vec<_> = choice.split("  - name: ").skip(1).collect();
    assert_eq!(links.len(), 3);
    let link = |name: &str| *links.iter().find(|l| l.starts_with(name)).unwrap();
    assert!(link("Security problem").contains(PRIVATE));
    let bug = link("A plugin does not work");
    assert!(bug.contains("docs/reporting.md#a-plugin-does-not-work"));
    assert!(read("docs/reporting.md").contains("\n### A plugin does not work\n"));
    assert!(read("SECURITY.md").contains(PRIVATE));
}

/// Issues are public, so every form sends everybody with a security problem
/// away.
#[test]
fn no_public_form_asks_about_security() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/ISSUE_TEMPLATE");
    let mut forms: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    forms.sort();
    let forms: Vec<_> = forms.iter().filter(|f| *f != "config.yml").collect();
    assert_eq!(forms, ["confirm-publisher.yml", "policy-complaint.yml"]);

    for name in forms {
        let form = read(&format!(".github/ISSUE_TEMPLATE/{name}"));
        let (warning, fields) = form.split_once("  - type: input\n").unwrap();
        assert!(warning.contains(PRIVATE), "{name}");
        assert!(warning.contains("This issue is public."), "{name}");
        // The fields mention it once: in the box that everybody has to tick.
        let (questions, last) = fields.split_once("  - type: checkboxes\n").unwrap();
        for word in ["security", "vulnerab", "exploit", "harm"] {
            assert!(!questions.to_lowercase().contains(word), "{name}: {word}");
        }
        assert!(
            last.contains("This is not about a security problem"),
            "{name}"
        );
        assert!(last.contains("required: true"), "{name}");
    }
}
