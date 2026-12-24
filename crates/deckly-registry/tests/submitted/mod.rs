//! A made-up submission: Sample Sky 0.0.4, its package and everything that
//! GitHub and cargo-audit would say about it. Nothing here needs a network.
#![allow(dead_code)]

use super::common::{Registry, SKY, approval, copy, edit};
use deckly_registry::Authorization;
use deckly_registry::submission::{
    self, Approved, Check, Failure, Outside, Report, Request, Status, WORKFLOW,
};
use deckly_verify_build::Provenance;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const REPOSITORY: &str = "deckly-fixtures/sample-sky";
pub const COMMIT: &str = "4444444444444444444444444444444444444444";
/// The source commit of the published 0.0.2.
pub const OLD_COMMIT: &str = "8c531ed469edbd05268156533b3ccefb8e11ef89";
pub const BUILDER: &str = "deckly-fixtures/workflows/.github/workflows/build-plugin.yml@bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
pub const SUBMITTER: u64 = 201;

/// The registry on GitHub, and its state.
pub const REGISTRY: &str = "deckly-app/marketplace";
pub const PULL_REQUEST: u64 = 12;
pub const HEAD: &str = "3333333333333333333333333333333333333333";
pub const BASE: &str = "5555555555555555555555555555555555555555";
pub const MERGE: &str = "6666666666666666666666666666666666666666";
pub const RUN: u64 = 77;
/// The branch is called sky/new&release, which must not end the query.
pub const ACTIVITY: &str =
    "repos/someone/marketplace/activity?ref=refs%2Fheads%2Fsky%2Fnew%26release&per_page=100";
pub const OPEN_PULLS: &str = "/pulls?state=open&sort=created&direction=asc&per_page=100&page=1";
/// From the fixture's `policy.json`.
pub const OWNER: u64 = 10;
pub const MAINTAINER: u64 = 11;
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

pub struct Submission {
    pub registry: Registry,
    pub submitted: Registry,
    pub outside: Fake,
    pub version: String,
}

pub struct Fake {
    pub github: BTreeMap<String, Result<Vec<u8>, Failure>>,
    /// The evidence for the package, and the builder that signed it.
    pub evidence: Result<(Provenance, String), String>,
    pub vulnerabilities: Vec<Value>,
    pub warnings: Value,
    pub audit_error: Option<String>,
    pub audit_ignores: Value,
    pub asked: RefCell<Vec<String>>,
    /// Once the first path was asked for, these answers count instead.
    pub then: Option<(String, BTreeMap<String, Vec<u8>>)>,
}

impl Outside for Fake {
    fn github(&self, path: &str, _accept: &str, max: u64) -> Result<Vec<u8>, Failure> {
        let changed = self
            .then
            .as_ref()
            .filter(|(when, _)| self.asked.borrow().contains(when))
            .and_then(|(_, answers)| answers.get(path));
        self.asked.borrow_mut().push(path.into());
        let answer = changed
            .map(|a| Ok(a.clone()))
            .or_else(|| self.github.get(path).cloned());
        let answer = answer.unwrap_or(Err(Failure::Missing))?;
        if answer.len() as u64 > max {
            return Err(Failure::NotRun("too large".into()));
        }
        Ok(answer)
    }

    fn provenance(
        &self,
        package: &Path,
        repository: &str,
        commit: &str,
        builder: &str,
    ) -> Result<Provenance, String> {
        assert_eq!((repository, commit), (REPOSITORY, COMMIT));
        let (found, signer) = self.evidence.as_ref().map_err(Clone::clone)?;
        if signer != builder {
            return Err(format!("it was built by {signer}, not by {builder}"));
        }
        assert!(package.is_file());
        Ok(Provenance {
            package_sha256: found.package_sha256.clone(),
            repository: repository.into(),
            repository_id: found.repository_id.clone(),
            commit: commit.into(),
            builder: builder.into(),
            runs: found.runs.clone(),
        })
    }

    fn audit(&self, lockfile: &Path) -> Result<Vec<u8>, String> {
        if let Some(e) = &self.audit_error {
            return Err(e.clone());
        }
        let count = fs::read_to_string(lockfile)
            .unwrap()
            .matches("[[package]]")
            .count();
        let found = &self.vulnerabilities;
        let report = json!({
            "database": {"advisory-count": 1, "last-commit": "d".repeat(40)},
            "lockfile": {"dependency-count": count},
            "settings": {
                "target_arch": [], "target_os": [], "severity": null,
                "ignore": self.audit_ignores, "informational_warnings": []
            },
            "vulnerabilities": {"found": !found.is_empty(), "count": found.len(), "list": found},
            "warnings": self.warnings,
        });
        Ok(report.to_string().into_bytes())
    }
}

fn url(version: &str) -> String {
    format!(
        "https://github.com/{REPOSITORY}/releases/download/v{version}/com.example.sky-{version}.decklyPlugin"
    )
}

pub fn lock(crates: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut text =
        "version = 4\n\n[[package]]\nname = \"sample-sky\"\nversion = \"0.0.4\"\n".to_owned();
    for (name, version, source) in crates {
        text += &format!(
            "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{source}\"\n"
        );
    }
    text.into_bytes()
}

impl Submission {
    /// A submission without blockers.
    pub fn good() -> Self {
        Self::of("0.0.4", &[])
    }

    /// The same for `version`, in a registry that does not have `without`.
    pub fn of(version: &str, without: &[&str]) -> Self {
        let (registry, submitted) = (Registry::fixture(), Registry::fixture());
        let template = fs::read(submitted.release(SKY, "0.0.2")).unwrap();
        for registry in [&registry, &submitted] {
            for old in without {
                let old = registry.release(SKY, old);
                let _ = fs::remove_file(approval(&old));
                fs::remove_file(old).unwrap();
            }
        }
        let record = submitted.release(SKY, version);
        fs::write(&record, template).unwrap();
        let url = url(version);
        edit(&record, |r| {
            r["version"] = version.into();
            r["review"] = "pending".into();
            r["source"]["revision"] = COMMIT.into();
            r["changelog"] = "Adds sunrise alerts.".into();
            r["packages"][0]["url"] = url.into();
            r["access"] = json!([
                {"what": "Network: sky.example.com", "why": "Loads the made-up conditions."},
                {"what": "Network: alerts.example.com", "why": "Loads made-up alerts."}
            ]);
        });
        let mut this = Self {
            registry,
            submitted,
            outside: Fake {
                github: BTreeMap::new(),
                evidence: Err(String::new()),
                vulnerabilities: Vec::new(),
                warnings: json!({}),
                audit_error: None,
                audit_ignores: json!([]),
                asked: RefCell::default(),
                then: None,
            },
            version: version.into(),
        };
        this.answer("", json!({
            "id": 7001, "full_name": REPOSITORY, "owner": {"login": "deckly-fixtures", "id": 200},
            "private": false, "fork": false, "archived": false
        }));
        // An annotated tag.
        let tag = "a".repeat(40);
        this.answer(
            &format!("/git/ref/tags/v{version}"),
            json!({"object": {"sha": tag, "type": "tag"}}),
        );
        this.answer(
            &format!("/git/tags/{tag}"),
            json!({"object": {"sha": COMMIT, "type": "commit"}}),
        );
        this.answer(
            &format!("/license?ref={COMMIT}"),
            json!({"path": "LICENSE", "license": {"spdx_id": "MIT"}}),
        );
        this.lockfile(
            COMMIT,
            "Cargo.lock",
            &lock(&[
                ("deckly-sdk", "0.0.2", CRATES_IO),
                ("sunrise", "1.1.0", CRATES_IO),
            ]),
        );
        this.lockfile(
            OLD_COMMIT,
            "Cargo.lock",
            &lock(&[
                ("deckly-sdk", "0.0.1", CRATES_IO),
                ("moonrise", "0.3.0", CRATES_IO),
            ]),
        );
        let mut manifest = manifest();
        manifest["version"] = version.into();
        this.package(&zip(&files_with(&manifest)));
        this
    }

    pub fn answer(&mut self, path: &str, answer: Value) {
        let answer = answer.to_string().into_bytes();
        self.outside
            .github
            .insert(format!("repos/{REPOSITORY}{path}"), Ok(answer));
    }

    pub fn change_answer(&mut self, path: &str, change: impl FnOnce(&mut Value)) {
        let key = format!("repos/{REPOSITORY}{path}");
        let old = self.outside.github[&key].clone().unwrap();
        let mut value = serde_json::from_slice(&old).unwrap();
        change(&mut value);
        self.answer(path, value);
    }

    pub fn fail(&mut self, path: &str, failure: Failure) {
        self.outside
            .github
            .insert(format!("repos/{REPOSITORY}{path}"), Err(failure));
    }

    pub fn lockfile(&mut self, commit: &str, path: &str, content: &[u8]) {
        let sha = &deckly_catalog::sha256(content)[..40];
        self.answer(
            &format!("/git/trees/{commit}?recursive=1"),
            json!({"truncated": false, "tree": [
                {"path": "src/main.rs", "mode": "100644", "type": "blob", "sha": COMMIT},
                {"path": path, "mode": "100644", "type": "blob", "sha": sha}
            ]}),
        );
        self.outside.github.insert(
            format!("repos/{REPOSITORY}/git/blobs/{sha}"),
            Ok(content.to_vec()),
        );
    }

    /// Releases this package: the record, GitHub and the evidence agree.
    pub fn package(&mut self, bytes: &[u8]) {
        let sha256 = deckly_catalog::sha256(bytes);
        self.edit(|r| {
            r["packages"][0]["bytes"] = bytes.len().into();
            r["packages"][0]["sha256"] = sha256.clone().into();
        });
        self.answer(
            &format!("/releases/tags/v{}", self.version),
            json!({
                "draft": false, "prerelease": false, "immutable": true,
                "assets": [{
                    "id": 9001, "size": bytes.len(), "digest": format!("sha256:{sha256}"),
                    "browser_download_url": url(&self.version)
                }]
            }),
        );
        self.outside.github.insert(
            format!("repos/{REPOSITORY}/releases/assets/9001"),
            Ok(bytes.to_vec()),
        );
        let found = Provenance {
            package_sha256: sha256,
            repository: REPOSITORY.into(),
            repository_id: "7001".into(),
            commit: COMMIT.into(),
            builder: BUILDER.into(),
            runs: vec![format!(
                "https://github.com/{REPOSITORY}/actions/runs/1/attempts/1"
            )],
        };
        self.outside.evidence = Ok((found, BUILDER.into()));
    }

    pub fn edit(&self, change: impl FnOnce(&mut Value)) {
        edit(&self.submitted.release(SKY, &self.version), change);
    }

    /// Makes it pull request 12 of the registry, opened and pushed by
    /// `submitter`.
    pub fn open_by(mut self, submitter: u64) -> Self {
        for (registry, commit) in [(&self.registry, BASE), (&self.submitted, MERGE)] {
            fs::create_dir_all(registry.root().join(".git")).unwrap();
            fs::write(registry.root().join(".git/HEAD"), format!("{commit}\n")).unwrap();
        }
        self.registry_answer("", json!({"default_branch": "main"}));
        self.registry_answer(
            "/git/ref/heads/main",
            json!({"object": {"sha": BASE, "type": "commit"}}),
        );
        self.registry_answer(
            &format!("/pulls/{PULL_REQUEST}"),
            json!({
                "state": "open", "user": {"id": submitter}, "base": {"ref": "main"},
                "head": {"sha": HEAD, "ref": "sky/new&release", "repo": {"full_name": "someone/marketplace"}},
                "merge_commit_sha": MERGE
            }),
        );
        self.registry_answer(
            &format!("/git/commits/{MERGE}"),
            json!({"parents": [{"sha": BASE}, {"sha": HEAD}]}),
        );
        self.pushed(&[(HEAD, submitter)]);
        self.open_pulls(&[(PULL_REQUEST, submitter)]);
        let path = format!("plugins/{SKY}/releases/{}.json", self.version);
        let record = fs::read(self.submitted.root().join(&path)).unwrap();
        self.proposes(HEAD, &[(&path, &record)]);
        self.started_by(MAINTAINER);
        self
    }

    pub fn open(self) -> Self {
        self.open_by(SUBMITTER)
    }

    pub fn registry_answer(&mut self, path: &str, answer: Value) {
        self.outside.github.insert(
            format!("repos/{REGISTRY}{path}"),
            Ok(answer.to_string().into_bytes()),
        );
    }

    pub fn change_registry_answer(&mut self, path: &str, change: impl FnOnce(&mut Value)) {
        let old = self.outside.github[&format!("repos/{REGISTRY}{path}")].clone();
        let mut value = serde_json::from_slice(&old.unwrap()).unwrap();
        change(&mut value);
        self.registry_answer(path, value);
    }

    /// GitHub's log of pushes; `pushes` has the oldest first.
    pub fn pushed(&mut self, pushes: &[(&str, u64)]) {
        let log: Vec<_> = pushes
            .iter()
            .rev()
            .map(|(commit, by)| {
                json!({
                    "after": commit, "ref": "refs/heads/sky/new&release", "actor": {"id": by},
                    "activity_type": "push"
                })
            })
            .collect();
        self.outside
            .github
            .insert(ACTIVITY.into(), Ok(json!(log).to_string().into_bytes()));
    }

    pub fn open_pulls(&mut self, pulls: &[(u64, u64)]) {
        let pulls: Vec<_> = pulls
            .iter()
            .map(|(number, by)| json!({"number": number, "user": {"id": by}}))
            .collect();
        self.registry_answer(OPEN_PULLS, json!(pulls));
    }

    /// What the pull request's `commit` changes in the registry.
    pub fn proposes(&mut self, commit: &str, files: &[(&str, &[u8])]) {
        let mut list = Vec::new();
        for (path, bytes) in files {
            let sha = &deckly_catalog::sha256(bytes)[..40];
            list.push(json!({"filename": path, "sha": sha, "status": "added"}));
            self.outside.github.insert(
                format!("repos/{REGISTRY}/git/blobs/{sha}"),
                Ok(bytes.to_vec()),
            );
        }
        self.registry_answer(
            &format!("/compare/{BASE}...{commit}"),
            json!({"files": list}),
        );
    }

    /// The approval workflow was started by this account.
    pub fn started_by(&mut self, account: u64) {
        self.registry_answer(
            &format!("/actions/runs/{RUN}"),
            json!({
                "event": "workflow_dispatch", "path": WORKFLOW, "run_attempt": 1,
                "head_sha": BASE, "created_at": "2026-12-24T10:00:00Z",
                "actor": {"id": account}, "triggering_actor": {"id": account}
            }),
        );
    }

    pub fn check_pull(&self) -> Report {
        self.try_check_pull().unwrap()
    }

    pub fn try_check_pull(&self) -> Result<Report, String> {
        submission::check_pull(
            &self.registry.root(),
            &self.submitted.root(),
            REGISTRY,
            PULL_REQUEST,
            &self.outside,
        )
    }

    /// The approval of what the pull request proposes right now.
    pub fn request(&self, authorization: Authorization) -> Request {
        Request {
            repository: REGISTRY.into(),
            pull_request: PULL_REQUEST,
            head: HEAD.into(),
            candidate: self.check_pull().candidate,
            authorization,
            run: RUN,
        }
    }

    pub fn approve(&self, request: &Request) -> Result<Approved, Vec<String>> {
        submission::approve(
            &self.registry.root(),
            &self.submitted.root(),
            request,
            &self.outside,
        )
    }

    #[track_caller]
    pub fn refused(&self, request: &Request, problem: &str) {
        let problems = self.approve(request).unwrap_err();
        assert!(
            problems.iter().any(|p| p.contains(problem)),
            "no {problem:?} in {problems:#?}"
        );
    }

    pub fn check_by(&self, submitter: u64) -> Report {
        submission::check(
            &self.registry.root(),
            &self.submitted.root(),
            submitter,
            &self.outside,
        )
        .unwrap()
    }

    pub fn check(&self) -> Report {
        self.check_by(SUBMITTER)
    }

    /// The report has a blocker of this check with this text.
    #[track_caller]
    pub fn blocked(&self, check: Check, text: &str) -> Report {
        let report = self.check();
        has(&report.blockers.first, check, text);
        let status = report.checks.iter().find(|(c, _)| *c == check).unwrap().1;
        assert!(matches!(status, Status::Blocked | Status::NotFinished));
        report
    }

    /// The same as a warning, with no blocker at all.
    #[track_caller]
    pub fn warned(&self, check: Check, text: &str) -> Report {
        let report = self.check();
        assert_eq!(report.blockers.count, 0, "{:?}", report.blockers);
        has(&report.warnings.first, check, text);
        report
    }
}

#[track_caller]
fn has(findings: &[submission::Finding], check: Check, text: &str) {
    assert!(
        findings
            .iter()
            .any(|f| f.check == check && f.text.contains(text)),
        "no {check:?} with {text:?} in {findings:#?}"
    );
}

/// Writes an approval to the registry, as the workflow does.
pub fn merge(registry: &Registry, approved: &Approved) {
    let out = registry.out("approved");
    submission::write_approved(approved, &out).unwrap();
    copy(&out.join("files"), &registry.root());
    fs::remove_dir_all(out).unwrap();
}

/// One entry of an archive, honest or not.
#[derive(Clone)]
pub struct File {
    pub name: String,
    pub bytes: Vec<u8>,
    pub mode: u32,
    pub claimed: Option<u32>,
    pub flags: u16,
    pub extra: Vec<u8>,
}

pub fn file(name: &str, bytes: impl Into<Vec<u8>>, mode: u32) -> File {
    File {
        name: name.into(),
        bytes: bytes.into(),
        mode,
        claimed: None,
        flags: 0,
        extra: Vec::new(),
    }
}

pub fn elf() -> Vec<u8> {
    let mut head = b"\x7fELF\x02\x01".to_vec();
    head.resize(18, 0);
    head.extend(62u16.to_le_bytes());
    head
}

pub fn pe() -> Vec<u8> {
    let mut head = b"MZ".to_vec();
    head.resize(0x3c, 0);
    head.extend(0x40u32.to_le_bytes());
    head.extend(b"PE\0\0");
    head.extend(0x8664u16.to_le_bytes());
    head
}

pub fn mach() -> Vec<u8> {
    let mut head = b"\xcf\xfa\xed\xfe".to_vec();
    head.extend(0x0100_000cu32.to_le_bytes());
    head
}

pub fn manifest() -> Value {
    json!({
        "id": SKY, "name": "Sample Sky", "version": "0.0.4", "protocol": 1,
        "author": "Example Sky Labs", "license": "MIT", "icon": "assets/sky.svg",
        "services": ["example.weather"],
        "programs": {
            "x86_64-unknown-linux-gnu": "bin/linux/sky",
            "x86_64-pc-windows-msvc": "bin/windows/sky.exe",
            "aarch64-apple-darwin": "bin/macos/sky"
        },
        "actions": [
            {"id": "com.example.sky.conditions", "name": "Current Conditions"},
            {"id": "com.example.sky.radar", "name": "Storm Radar"}
        ]
    })
}

pub fn files_with(manifest: &Value) -> Vec<File> {
    let path = |rest: &str| format!("{SKY}/{rest}");
    vec![
        file(&path("deckly-plugin.json"), manifest.to_string(), 0o100_644),
        file(&path("assets/sky.svg"), "<svg/>", 0o100_644),
        file(&path("bin/linux/sky"), elf(), 0o100_755),
        file(&path("bin/windows/sky.exe"), pe(), 0o100_755),
        file(&path("bin/macos/sky"), mach(), 0o100_755),
    ]
}

pub fn files() -> Vec<File> {
    files_with(&manifest())
}

pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, b| {
        (0..8).fold(crc ^ u32::from(*b), |c, _| {
            (c >> 1) ^ (0xedb8_8320 * (c & 1))
        })
    })
}

/// Writes exactly the entries it is given, which no proper zip library does.
pub fn zip(files: &[File]) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for file in files {
        let start = out.len() as u32;
        let size = file.bytes.len() as u32;
        let mut shared = Vec::new();
        shared.extend(20u16.to_le_bytes());
        shared.extend(file.flags.to_le_bytes());
        shared.extend([0; 6]); // stored, no date
        shared.extend(crc32(&file.bytes).to_le_bytes());
        shared.extend(size.to_le_bytes());
        shared.extend(file.claimed.unwrap_or(size).to_le_bytes());
        shared.extend((file.name.len() as u16).to_le_bytes());

        out.extend(b"PK\x03\x04");
        out.extend(&shared);
        out.extend(0u16.to_le_bytes());
        out.extend(file.name.as_bytes());
        out.extend(&file.bytes);

        list.extend(b"PK\x01\x02");
        list.extend((3u16 << 8 | 20).to_le_bytes());
        list.extend(&shared);
        list.extend((file.extra.len() as u16).to_le_bytes());
        list.extend([0; 6]); // no comment, first disk, no attributes
        list.extend((file.mode << 16).to_le_bytes());
        list.extend(start.to_le_bytes());
        list.extend(file.name.as_bytes());
        list.extend(&file.extra);
    }
    let start = out.len() as u32;
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}
