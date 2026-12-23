//! Runs the two real programs against copies of the fixture registry.
#![allow(dead_code)]

use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

pub const SKY: &str = "com.example.sky";
pub const DICE: &str = "com.example.dice";
pub const CLOCK: &str = "com.deckly.sample-clock";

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

fn run<S: AsRef<OsStr>>(program: &str, args: impl IntoIterator<Item = S>) -> Run {
    let out = Command::new(program).args(args).output().unwrap();
    Run {
        ok: out.status.success(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

/// A private copy of the fixture registry.
pub struct Registry {
    pub dir: TempDir,
}

impl Registry {
    pub fn fixture() -> Self {
        let dir = TempDir::new().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/registry");
        copy(&source, &dir.path().join("registry"));
        Self { dir }
    }

    pub fn root(&self) -> PathBuf {
        self.dir.path().join("registry")
    }

    pub fn plugin(&self, id: &str) -> PathBuf {
        self.root().join("plugins").join(id)
    }

    pub fn release(&self, id: &str, version: &str) -> PathBuf {
        self.plugin(id)
            .join("releases")
            .join(format!("{version}.json"))
    }

    pub fn out(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn validate(&self) -> Run {
        run(
            env!("CARGO_BIN_EXE_deckly-registry"),
            [OsStr::new("validate"), self.root().as_os_str()],
        )
    }

    pub fn generate(&self, out: &str) -> Run {
        run(
            env!("CARGO_BIN_EXE_deckly-registry"),
            [
                OsStr::new("generate"),
                self.root().as_os_str(),
                self.out(out).as_os_str(),
            ],
        )
    }

    pub fn generate_after(&self, previous: &str, out: &str) -> Run {
        run(
            env!("CARGO_BIN_EXE_deckly-registry"),
            [
                OsStr::new("generate"),
                self.root().as_os_str(),
                self.out(out).as_os_str(),
                OsStr::new("--previous"),
                self.out(previous).join("catalog.json").as_os_str(),
            ],
        )
    }

    /// Runs the fixture client; `line` is split at spaces.
    pub fn client(&self, out: &str, line: &str) -> Run {
        let dir = self.out(out);
        let args = std::iter::once(dir.as_os_str()).chain(line.split(' ').map(OsStr::new));
        run(env!("CARGO_BIN_EXE_catalog-client"), args)
    }
}

pub fn edit(path: &Path, change: impl FnOnce(&mut Value)) {
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    change(&mut value);
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}

/// Every file below `dir` with its content.
pub fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().to_str().unwrap();
                files.insert(name.replace('\\', "/"), fs::read(&path).unwrap());
            }
        }
    }
    files
}

pub fn copy(from: &Path, to: &Path) {
    for (name, bytes) in tree(from) {
        let path = to.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}
