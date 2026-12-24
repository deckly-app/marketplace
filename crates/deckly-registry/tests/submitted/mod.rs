//! A made-up submission: Sample Sky 0.0.4, its package and everything that
//! GitHub and cargo-audit would say about it. Nothing here needs a network.
#![allow(dead_code)]

use super::common::{Registry, SKY, edit};
use deckly_registry::submission::{self, Check, Failure, Outside, Report, Status};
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
const URL: &str = "https://github.com/deckly-fixtures/sample-sky/releases/download/v0.0.4/com.example.sky-0.0.4.decklyPlugin";
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

pub struct Submission {
    pub registry: Registry,
    pub submitted: Registry,
    pub outside: Fake,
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
}

impl Outside for Fake {
    fn github(&self, path: &str, _accept: &str, max: u64) -> Result<Vec<u8>, Failure> {
        self.asked.borrow_mut().push(path.into());
        let answer = self.github.get(path).cloned();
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
        let (registry, submitted) = (Registry::fixture(), Registry::fixture());
        let record = submitted.release(SKY, "0.0.4");
        fs::copy(submitted.release(SKY, "0.0.2"), &record).unwrap();
        edit(&record, |r| {
            r["version"] = "0.0.4".into();
            r["review"] = "pending".into();
            r["source"]["revision"] = COMMIT.into();
            r["changelog"] = "Adds sunrise alerts.".into();
            r["packages"][0]["url"] = URL.into();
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
            },
        };
        this.answer("", json!({
            "id": 7001, "full_name": REPOSITORY, "owner": {"login": "deckly-fixtures", "id": 200},
            "private": false, "fork": false, "archived": false
        }));
        // An annotated tag.
        let tag = "a".repeat(40);
        this.answer(
            "/git/ref/tags/v0.0.4",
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
        this.package(&zip(&files()));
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
            "/releases/tags/v0.0.4",
            json!({
                "draft": false, "prerelease": false, "immutable": true,
                "assets": [{
                    "id": 9001, "size": bytes.len(), "digest": format!("sha256:{sha256}"),
                    "browser_download_url": URL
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
        edit(&self.submitted.release(SKY, "0.0.4"), change);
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
