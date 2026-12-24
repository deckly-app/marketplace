//! The one report about a candidate. It has no dates or paths of this
//! computer, so the same input gives the same bytes.
//!
//! Everything a submission says is hostile text: in Markdown it appears
//! only through [`code`].

use super::dependencies::Dependencies;
use crate::approval::Superseded;
use serde::Serialize;
use std::fmt::Write as _;

/// The first line. Whoever posts the report looks for their own comment
/// that starts with it and replaces that one.
pub const MARKER: &str = "<!-- deckly-submission-report -->";
/// GitHub refuses comments of more than 65,536 characters.
const MAX_MARKDOWN_BYTES: usize = 60_000;
/// Findings kept of each kind.
const MAX_FINDINGS: usize = 200;
const MAX_FINDING_BYTES: usize = 1024;

/// The mandatory checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Check {
    Record,
    Publisher,
    License,
    Release,
    Package,
    Provenance,
    Archive,
    Manifest,
    Images,
    Access,
    Dependencies,
}

const CHECKS: [(Check, &str); 11] = [
    (Check::Record, "Registry record"),
    (Check::Publisher, "Publisher and ID"),
    (Check::License, "License"),
    (Check::Release, "GitHub release and source commit"),
    (Check::Package, "Package address, size and SHA-256"),
    (Check::Provenance, "Built by an approved workflow"),
    (Check::Archive, "Archive structure and limits"),
    (Check::Manifest, "Manifest and programs"),
    (Check::Images, "Images"),
    (Check::Access, "Declared access"),
    (Check::Dependencies, "Dependencies and advisories"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Passed,
    Warnings,
    Blocked,
    /// It did not get to its end. Always comes with a blocker.
    NotFinished,
}

#[derive(Debug, Serialize)]
pub struct Finding {
    pub check: Check,
    pub text: String,
}

/// Findings in the order they were made; only the first ones are kept.
#[derive(Debug, Default, Serialize)]
pub struct Findings {
    pub count: usize,
    pub first: Vec<Finding>,
}

impl Findings {
    fn add(&mut self, check: Check, mut text: String) {
        self.count += 1;
        if self.first.len() < MAX_FINDINGS {
            text.truncate(text.floor_char_boundary(MAX_FINDING_BYTES));
            self.first.push(Finding { check, text });
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    /// The plugin and version, when exactly one candidate was found.
    pub id: Option<String>,
    pub version: Option<String>,
    /// SHA-256 over all files the submission changes: the same number means
    /// the same candidate.
    pub candidate: String,
    /// None when the check knew no pull request.
    pub proposal: Option<Proposal>,
    pub blockers: Findings,
    pub warnings: Findings,
    pub checks: Vec<(Check, Status)>,
    pub facts: Option<Facts>,
    #[serde(skip)]
    finished: Vec<Check>,
    #[serde(skip)]
    blocked: Vec<Check>,
    #[serde(skip)]
    warned: Vec<Check>,
}

/// Where the candidate comes from.
#[derive(Debug, Serialize)]
pub struct Proposal {
    pub pull_request: u64,
    /// The checked commit. An approval names it.
    pub head: String,
    /// The GitHub account that pushed it.
    pub pushed_by: u64,
    /// What the pull request proposed before, oldest first.
    pub superseded: Vec<Superseded>,
}

/// What the candidate is, for the reviewer.
#[derive(Debug, Default, Serialize)]
pub struct Facts {
    pub name: String,
    pub summary: String,
    pub publisher: String,
    pub publisher_name: String,
    /// The number of a GitHub account.
    pub submitter: u64,
    /// `https://github.com/<owner>/<name>`, checked.
    pub repository: String,
    /// GitHub's number for it, which outlives a rename.
    pub repository_id: Option<u64>,
    /// The full source commit, checked.
    pub revision: String,
    /// Version and source commit of the last published release.
    pub previous: Option<(String, String)>,
    pub license: String,
    pub deckly: String,
    pub protocol: u32,
    pub targets: Vec<Target>,
    pub access: Vec<Access>,
    /// Deckly's services that the packages' manifests name.
    pub services: Vec<String>,
    pub paid_services: Vec<String>,
    pub packages: Vec<Package>,
    pub dependencies: Option<Dependencies>,
}

#[derive(Debug, Serialize)]
pub struct Target {
    pub target: String,
    pub sessions: Vec<deckly_catalog::Session>,
    /// Since the last published release.
    pub change: Change,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    /// There is nothing to compare with.
    First,
    Same,
    Added,
    Changed,
    Removed,
}

impl Change {
    fn text(self) -> &'static str {
        match self {
            Self::First => "first release",
            Self::Same => "same",
            Self::Added => "**new**",
            Self::Changed => "**changed**",
            Self::Removed => "removed",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Access {
    pub what: String,
    pub why: String,
    pub change: Change,
}

#[derive(Debug, Default, Serialize)]
pub struct Package {
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    pub expanded_bytes: Option<u64>,
    pub files: Option<usize>,
    pub builder: Option<String>,
    /// The workflow runs that signed for it.
    pub runs: Vec<String>,
}

impl Report {
    pub fn new(candidate: String) -> Self {
        Self {
            format: 1,
            id: None,
            version: None,
            candidate,
            proposal: None,
            blockers: Findings::default(),
            warnings: Findings::default(),
            checks: Vec::new(),
            facts: None,
            finished: Vec::new(),
            blocked: Vec::new(),
            warned: Vec::new(),
        }
    }

    pub fn block(&mut self, check: Check, text: impl Into<String>) {
        self.blocked.push(check);
        self.blockers.add(check, text.into());
    }

    pub fn warn(&mut self, check: Check, text: impl Into<String>) {
        self.warned.push(check);
        self.warnings.add(check, text.into());
    }

    /// The check looked at everything it has to look at.
    pub fn finished(&mut self, check: Check) {
        self.finished.push(check);
    }

    pub fn is_blocked(&self, check: Check) -> bool {
        self.blocked.contains(&check)
    }

    /// Fills in the checks. One that did not finish blocks, whatever the
    /// reason, so forgetting one cannot look like passing it.
    pub fn close(mut self) -> Self {
        for (check, _) in CHECKS {
            let finished = self.finished.contains(&check);
            if !finished && !self.is_blocked(check) {
                self.block(check, "not checked, because of another blocker");
            }
            let status = if !finished {
                Status::NotFinished
            } else if self.is_blocked(check) {
                Status::Blocked
            } else if self.warned.contains(&check) {
                Status::Warnings
            } else {
                Status::Passed
            };
            self.checks.push((check, status));
        }
        self
    }

    /// The report as a comment for GitHub.
    pub fn markdown(&self) -> String {
        // Show less of everything until it fits.
        let mut text = String::new();
        for (items, chars) in [(50, 400), (20, 200), (8, 120), (3, 60)] {
            text = self.render(&Limits { items, chars });
            if text.len() <= MAX_MARKDOWN_BYTES {
                break;
            }
        }
        text
    }

    fn render(&self, limits: &Limits) -> String {
        let mut out = format!("{MARKER}\n");
        let title = match (&self.id, &self.version) {
            (Some(id), Some(version)) => {
                format!("{} {}", limits.code(id), limits.code(version))
            }
            _ => "no single candidate".into(),
        };
        let result = match self.blockers.count {
            0 => "No blockers",
            _ => "Blocked",
        };
        // Writing to a String cannot fail.
        let _ = write!(
            out,
            "## Submission check: {title}\n\n\
             **{result}**: {}, {}. This is not an approval: a maintainer decides about \
             exactly this candidate.\n\n\
             Candidate {}\n",
            count(self.blockers.count, "blocker"),
            count(self.warnings.count, "warning"),
            limits.code(&self.candidate),
        );
        if let Some(proposal) = &self.proposal {
            let _ = writeln!(
                out,
                "\nHead {} of pull request {}, pushed by GitHub account {}\n\n\
                 An approval names both numbers. Any change to the submission needs a new check \
                 and a new approval.",
                limits.code(&proposal.head),
                proposal.pull_request,
                proposal.pushed_by
            );
        }
        for (title, findings) in [("Blockers", &self.blockers), ("Warnings", &self.warnings)] {
            let lines = findings.first.iter().map(|finding| {
                let check = name(finding.check);
                format!("- {check}: {}", limits.code(&finding.text))
            });
            limits.section(&mut out, title, lines, findings.count);
        }
        out.push_str("\n### Checks\n\n| Check | Result |\n| --- | --- |\n");
        for (check, status) in &self.checks {
            let status = match status {
                Status::Passed => "passed",
                Status::Warnings => "passed with warnings",
                Status::Blocked => "**blocked**",
                Status::NotFinished => "**not finished**",
            };
            let _ = writeln!(out, "| {} | {status} |", name(*check));
        }
        if let Some(proposal) = &self.proposal {
            let lines = proposal.superseded.iter().map(|s| {
                format!(
                    "- {}, pushed by GitHub account {} in {}",
                    limits.code(&s.version.to_string()),
                    s.pushed_by,
                    limits.code(&s.head)
                )
            });
            let count = proposal.superseded.len();
            limits.section(&mut out, "Superseded candidates", lines, count);
        }
        if let Some(facts) = &self.facts {
            facts.render(&mut out, limits);
        }
        out.push_str(
            "\n### For the reviewer\n\n\
             No submitted code was built or started. These checks cannot show that a plugin \
             is harmless. Read the source for code that updates itself, downloads programs, \
             runs logic from a server or is obfuscated, and compare what it does with the \
             access above. Look at the images and the texts.\n",
        );
        out
    }
}

impl Facts {
    fn render(&self, out: &mut String, limits: &Limits) {
        let code = |text: &str| limits.code(text);
        let commit = |revision: &str| revision.get(..12).unwrap_or(revision).to_owned();
        out.push_str("\n### Source\n\n| | |\n| --- | --- |\n");
        // The repository and commits passed the record check: no character in
        // them can end a link.
        let (repository, revision) = (&self.repository, &self.revision);
        let source = match &self.previous {
            Some((version, old)) => format!(
                "[all changes since {version}]({repository}/compare/{old}...{revision}) \
                 (`{}` to `{}`)",
                commit(old),
                commit(revision)
            ),
            None => format!(
                "[first release: the full source]({repository}/tree/{revision}) (`{}`)",
                commit(revision)
            ),
        };
        let number = self
            .repository_id
            .map_or(String::new(), |id| format!(" (number {id})"));
        for (what, value) in [
            ("Name", code(&self.name)),
            ("Summary", code(&self.summary)),
            (
                "Publisher",
                format!("{} {}", code(&self.publisher), code(&self.publisher_name)),
            ),
            ("Submitted by", format!("GitHub account {}", self.submitter)),
            ("Repository", format!("{}{number}", code(repository))),
            ("To review", source),
            ("License", code(&self.license)),
            ("Deckly", code(&self.deckly)),
            ("Plugin protocol", self.protocol.to_string()),
        ] {
            let _ = writeln!(out, "| {what} | {value} |");
        }

        let rows = self.targets.iter().map(|t| {
            let sessions: Vec<_> = t
                .sessions
                .iter()
                .map(|s| match s {
                    deckly_catalog::Session::X11 => "X11",
                    deckly_catalog::Session::Wayland => "Wayland",
                })
                .collect();
            format!(
                "| {} | {} | {} |",
                code(&t.target),
                sessions.join(", "),
                t.change.text()
            )
        });
        limits.table(out, "Targets", ["Target", "Sessions", "Change"], rows);

        let rows = self.access.iter().map(|a| {
            format!(
                "| {} | {} | {} |",
                code(&a.what),
                code(&a.why),
                a.change.text()
            )
        });
        limits.table(out, "Declared access", ["What", "Why", "Change"], rows);
        for (what, list) in [
            ("Deckly services in the manifest", &self.services),
            ("Paid services", &self.paid_services),
        ] {
            let shown: Vec<_> = list.iter().take(limits.items).map(|s| code(s)).collect();
            let shown = if shown.is_empty() {
                "none".into()
            } else {
                shown.join(", ")
            };
            let _ = writeln!(out, "\n{what}: {shown}{}", limits.more(list.len()));
        }

        out.push_str("\n### Dependencies\n\n");
        match &self.dependencies {
            None => out.push_str("Not known.\n"),
            Some(found) => {
                for (path, packages) in &found.lockfiles {
                    let _ = writeln!(out, "- {}: {}", code(path), count(*packages, "package"));
                }
                let database = found
                    .database
                    .as_ref()
                    .map_or("not checked".into(), |commit| {
                        format!("RustSec database {}", code(commit))
                    });
                let _ = writeln!(out, "- Advisories: {database}");
                match &found.changes {
                    None => out.push_str("- Not compared with a published release\n"),
                    Some(changes) => {
                        let _ = writeln!(
                            out,
                            "- Since the last published release: {}",
                            count(changes.len(), "change")
                        );
                        for change in changes.iter().take(limits.items) {
                            let _ = writeln!(out, "  - {}", code(change));
                        }
                        if changes.len() > limits.items {
                            let _ = writeln!(out, "  -{}", limits.more(changes.len()));
                        }
                    }
                }
            }
        }

        out.push_str("\n### Packages\n\n");
        for package in &self.packages {
            let _ = writeln!(
                out,
                "- {}\n  - {} bytes, SHA-256 {}",
                code(&package.url),
                package.bytes,
                code(&package.sha256)
            );
            if let (Some(expanded), Some(files)) = (package.expanded_bytes, package.files) {
                let files = count(files, "file");
                let _ = writeln!(out, "  - {files}, {expanded} bytes unpacked");
            }
            if let Some(builder) = &package.builder {
                let _ = writeln!(out, "  - built by {}", code(builder));
            }
            for run in package.runs.iter().take(limits.items) {
                let _ = writeln!(out, "  - in {}", code(run));
            }
        }
    }
}

fn name(check: Check) -> &'static str {
    CHECKS
        .iter()
        .find(|(c, _)| *c == check)
        .map_or("", |(_, name)| name)
}

fn count(n: usize, what: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {what}{s}")
}

/// How much of a report is shown.
struct Limits {
    items: usize,
    chars: usize,
}

impl Limits {
    fn code(&self, text: &str) -> String {
        code(text, self.chars)
    }

    /// Says what was left out of a list of `count`.
    fn more(&self, count: usize) -> String {
        match count.saturating_sub(self.items) {
            0 => String::new(),
            more => format!(" and {more} more in report.json"),
        }
    }

    fn section(
        &self,
        out: &mut String,
        title: &str,
        lines: impl Iterator<Item = String>,
        count: usize,
    ) {
        if count == 0 {
            return;
        }
        let _ = write!(out, "\n### {title}\n\n");
        for line in lines.take(self.items) {
            let _ = writeln!(out, "{line}");
        }
        if count > self.items {
            let _ = writeln!(out, "-{}", self.more(count));
        }
    }

    fn table(
        &self,
        out: &mut String,
        title: &str,
        head: [&str; 3],
        rows: impl ExactSizeIterator<Item = String>,
    ) {
        let _ = write!(out, "\n### {title}\n\n");
        let count = rows.len();
        if count == 0 {
            out.push_str("None.\n");
            return;
        }
        let [a, b, c] = head;
        let _ = writeln!(out, "| {a} | {b} | {c} |\n| --- | --- | --- |");
        for row in rows.take(self.items) {
            let _ = writeln!(out, "{row}");
        }
        if count > self.items {
            let _ = writeln!(out, "\nThere are{}.", self.more(count));
        }
    }
}

/// Shows hostile text on one line. Every ASCII punctuation mark becomes a
/// character reference, so nothing in it is Markdown or HTML, and GitHub
/// makes no mentions, issue references or links inside `<code>`. Characters
/// that are invisible or turn the reading direction are spelled out.
fn code(text: &str, max: usize) -> String {
    let mut out = String::from("<code>");
    for (at, c) in text.chars().enumerate() {
        if at == max {
            out.push('…');
            break;
        }
        match c {
            '\n' | '\t' | '\r' => out.push(' '),
            c if c.is_ascii_punctuation() => {
                let _ = write!(out, "&#{};", u32::from(c));
            }
            c if c.is_control() || is_invisible(c) => {
                let _ = write!(out, "&#91;U&#43;{:04X}&#93;", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push_str("</code>");
    out
}

fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
        | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_text_is_neither_markdown_nor_html() {
        let hostile = "@team #1 <img src=x> [a](https://x.example) `|` **b**\n# h\u{202e}\u{7}";
        let shown = code(hostile, 400);
        let inner = shown
            .strip_prefix("<code>")
            .and_then(|s| s.strip_suffix("</code>"))
            .unwrap();
        // Only our own character references are left of the punctuation.
        let rest = inner.replace("&#", "").replace(';', "");
        assert!(
            !rest.contains(|c: char| c.is_ascii_punctuation()),
            "{inner}"
        );
        assert!(!rest.contains(char::is_control));
        assert!(inner.contains("U&#43;202E") && inner.contains("U&#43;0007"));
        assert_eq!(code("abcdef", 3), "<code>abc…</code>");
    }

    #[test]
    fn a_report_always_fits_into_a_comment() {
        let mut report = Report::new("0".repeat(64));
        for _ in 0..5000 {
            report.block(Check::Record, "<@&|".repeat(1000));
            report.warn(Check::Access, "\u{202e}".repeat(1000));
        }
        report.facts = Some(Facts {
            name: "@".repeat(200),
            access: (0..32)
                .map(|_| Access {
                    what: "@".repeat(500),
                    why: "|".repeat(500),
                    change: Change::Added,
                })
                .collect(),
            services: vec!["*".repeat(64); 64],
            paid_services: vec!["*".repeat(200); 16],
            packages: (0..16)
                .map(|_| Package {
                    url: "_".repeat(2048),
                    runs: vec!["_".repeat(2048); 100],
                    ..Package::default()
                })
                .collect(),
            dependencies: Some(Dependencies {
                lockfiles: vec![("_".repeat(4096), 1); 8],
                changes: Some(vec!["_".repeat(4096); 5000]),
                ..Dependencies::default()
            }),
            ..Facts::default()
        });
        let text = report.close().markdown();
        assert!(text.len() <= MAX_MARKDOWN_BYTES, "{}", text.len());
        assert!(text.contains("**Blocked**: 5010 blockers, 5000 warnings"));
        assert!(text.contains("more in report&#46;json") || text.contains("more in report.json"));
    }

    #[test]
    fn a_check_that_was_forgotten_blocks() {
        let report = Report::new(String::new()).close();
        assert_eq!(report.blockers.count, CHECKS.len());
        assert!(report.checks.iter().all(|(_, s)| *s == Status::NotFinished));
    }
}
