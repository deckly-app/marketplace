//! Runs the real tool with throwaway keys in temporary folders. Tests build
//! it for the `test` environment.
#![allow(dead_code)]

use deckly_registry::publish::{Publication, read_signed};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tempfile::TempDir;

pub const PASSPHRASE: &str = "made up for one test";
pub const OTHER_PASSPHRASE: &str = "another one, also made up";

pub struct Run {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    #[track_caller]
    pub fn success(self) -> String {
        assert!(self.ok, "failed: {}", self.stderr);
        self.stdout
    }

    #[track_caller]
    pub fn refused(self, expected: &str) {
        assert!(!self.ok, "succeeded: {}", self.stdout);
        assert!(
            self.stderr.contains(expected),
            "expected {expected:?} in: {}",
            self.stderr
        );
    }
}

/// A folder with the owner's keys, the offline documents in `trust`, and a
/// host.
pub struct Market {
    dir: TempDir,
}

impl Market {
    /// Empty.
    pub fn new() -> Self {
        Self {
            dir: TempDir::new().unwrap(),
        }
    }

    /// With the keys `offline` and `signer` and the first root.
    pub fn with_root() -> Self {
        let market = Self::new();
        market.new_offline_key("offline", PASSPHRASE).success();
        market.new_signer_key("signer").success();
        market.first_root("offline", "signer.pub", "365").success();
        market
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn text(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    /// Runs `line`, split at spaces, in the folder. `key` is the publishing
    /// job's secret.
    pub fn run_with(&self, line: &str, input: &str, key: Option<&str>) -> Run {
        self.run_args(line.split(' '), input, key)
    }

    pub fn run_args<'a>(
        &self,
        args: impl IntoIterator<Item = &'a str>,
        input: &str,
        key: Option<&str>,
    ) -> Run {
        let mut command = Command::new(env!("CARGO_BIN_EXE_deckly-sign"));
        command
            .args(args)
            .current_dir(self.dir.path())
            .env_remove("DECKLY_SIGNING_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(key) = key {
            command.env("DECKLY_SIGNING_KEY", key);
        }
        let mut child = command.spawn().unwrap();
        // It may refuse before it reads.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let out = child.wait_with_output().unwrap();
        Run {
            ok: out.status.success(),
            stdout: String::from_utf8(out.stdout).unwrap(),
            stderr: String::from_utf8(out.stderr).unwrap(),
        }
    }

    pub fn run(&self, line: &str) -> Run {
        self.run_with(line, "", None)
    }

    pub fn new_offline_key(&self, file: &str, passphrase: &str) -> Run {
        let line = format!("new-offline-key {file}");
        self.run_with(&line, &format!("{passphrase}\n"), None)
    }

    pub fn new_signer_key(&self, file: &str) -> Run {
        self.run(&format!("new-signer-key {file}"))
    }

    pub fn first_root(&self, key: &str, signer: &str, days: &str) -> Run {
        let line = format!("first-root trust --key {key} --signer {signer} --days {days}");
        self.run_with(&line, &format!("{PASSPHRASE}\n"), None)
    }

    /// `more` are further options, with a space before each.
    pub fn next_root(&self, key: &str, more: &str, passphrases: &[&str]) -> Run {
        let line = format!("next-root trust --key {key} --days 365{more}");
        let input: String = passphrases.iter().map(|p| format!("{p}\n")).collect();
        self.run_with(&line, &input, None)
    }

    /// The fixture registry's catalog.
    pub fn generate(&self, out: &str) {
        let registry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/registry");
        let snapshot = deckly_registry::load(&registry).unwrap();
        deckly_registry::write(&snapshot, &self.path(out)).unwrap();
    }

    /// A catalog without plugins.
    pub fn generate_empty(&self, out: &str) {
        let catalog = r#"{"format":1,"listings":[]}"#;
        let revocations = r#"{"format":1,"revocations":[]}"#;
        fs::create_dir(self.path(out)).unwrap();
        fs::write(self.path(out).join("catalog.json"), catalog).unwrap();
        fs::write(self.path(out).join("revocations.json"), revocations).unwrap();
    }

    /// Signs as the publishing job does. The key comes from the environment.
    pub fn sign(&self, generated: &str, site: &str, out: &str, more: &str) -> Run {
        self.sign_with("signer", generated, site, out, more)
    }

    pub fn sign_with(&self, key: &str, generated: &str, site: &str, out: &str, more: &str) -> Run {
        let line = format!("sign {generated} trust {site} {out} --days 28{more}");
        self.run_with(&line, "", Some(&self.text(key)))
    }

    /// What `deckly-registry publish` does.
    pub fn publish(&self, generated: &str, signed: &str, site: &str) -> Result<(), Vec<String>> {
        let signed = read_signed(&self.path(signed)).unwrap();
        let publication = Publication::prepare(&self.path(generated), &signed, &self.path(site))?;
        publication.finish().map_err(|e| vec![e])
    }

    /// The first publication, of the fixture registry, in the folder `site`.
    pub fn published() -> Self {
        let market = Self::with_root();
        market.generate("one");
        market
            .sign("one", "site", "signed-one", " --first")
            .success();
        market.publish("one", "signed-one", "site").unwrap();
        market
    }

    pub fn copy(&self, from: &str, to: &str) {
        copy(&self.path(from), &self.path(to));
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
