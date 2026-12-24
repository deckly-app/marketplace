//! Runs the two real programs against copies of the fixture registry.
#![allow(dead_code)]

use serde_json::{Value, json};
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

    pub fn publish(&self, generated: &str, signed: &str, site: &str) -> Run {
        run(
            env!("CARGO_BIN_EXE_deckly-registry"),
            [
                OsStr::new("publish"),
                self.out(generated).as_os_str(),
                self.out(signed).as_os_str(),
                self.out(site).as_os_str(),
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

/// Changes a JSON file by hand. A change of an approved release needs
/// [`approve_by_hand`] too, which [`edit`] does.
pub fn edit_only(path: &Path, change: impl FnOnce(&mut Value)) {
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    change(&mut value);
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}

/// Changes a record as if it had been approved like that.
pub fn edit(path: &Path, change: impl FnOnce(&mut Value)) {
    edit_only(path, change);
    if path.parent().unwrap().ends_with("releases") {
        approve_by_hand(path);
    }
}

pub fn approval(release: &Path) -> PathBuf {
    let plugin = release.parent().unwrap().parent().unwrap();
    plugin.join("approvals").join(release.file_name().unwrap())
}

/// Writes a made-up approval of the release record `path` if it is approved,
/// and removes the one of a release that is pending again.
pub fn approve_by_hand(path: &Path) {
    let text = fs::read_to_string(path).unwrap();
    let record: Value = serde_json::from_str(&text).unwrap();
    let place = approval(path);
    if record["review"] == "pending" {
        let _ = fs::remove_file(&place);
    }
    if record["review"] != "approved" {
        return;
    }
    let plugin = path.parent().unwrap().parent().unwrap();
    let plugin = fs::read(plugin.join("plugin.json")).unwrap();
    let plugin: Value = serde_json::from_slice(&plugin).unwrap();
    let submitted = as_submitted(&text);
    let (id, version) = (plugin["id"].as_str().unwrap(), &record["version"]);
    // In the order the program writes them: the candidate is their SHA-256.
    let files = format!(
        r#"[{{"path":"plugins/{id}/releases/{}","sha256":"{}"}}]"#,
        path.file_name().unwrap().to_str().unwrap(),
        deckly_catalog::sha256(submitted.as_bytes())
    );
    let account = match plugin["publisher"]["id"].as_str().unwrap() {
        "deckly" => 100,
        "example-tabletop" => 300,
        _ => 200,
    };
    let approval = json!({
        "id": id, "version": version, "publisher": plugin["publisher"]["id"],
        "authorization": "independent review", "approver": 11,
        "approved_at": "2026-01-02T03:04:05Z", "run": 1, "pull_request": 1,
        "head": "1".repeat(40), "registry": "2".repeat(40),
        "submitter": account, "pushers": [account], "publisher_account": account,
        "builders": [format!(
            "deckly-fixtures/workflows/.github/workflows/build-plugin.yml@{}", "b".repeat(40)
        )],
        "previous": null, "candidate": deckly_catalog::sha256(files.as_bytes()),
        "files": serde_json::from_str::<Value>(&files).unwrap(), "superseded": []
    });
    fs::create_dir_all(place.parent().unwrap()).unwrap();
    let mut text = serde_json::to_string_pretty(&approval).unwrap();
    text.push('\n');
    fs::write(&place, text).unwrap();
}

/// The approved record as it was submitted.
fn as_submitted(text: &str) -> String {
    let changed = text
        .replacen(r#""review": "approved""#, r#""review": "pending""#, 1)
        .replacen(r#""review":"approved""#, r#""review":"pending""#, 1);
    assert_ne!(changed, text);
    changed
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
    write_tree(to, &tree(from));
}

pub fn write_tree(dir: &Path, files: &BTreeMap<String, Vec<u8>>) {
    for (name, bytes) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

/// The file of state record `n` of Sample Sky.
pub fn state_file(registry: &Registry, n: usize) -> PathBuf {
    registry.plugin(SKY).join(format!("states/{n}.json"))
}

/// Record `n` about Sample Sky, with `more` fields or other values.
pub fn decide(registry: &Registry, n: usize, state: &str, change: &str, more: Value) {
    let mut record = json!({
        "id": SKY, "state": state, "change": change, "account": 11,
        "at": format!("2026-02-0{n}T10:00:00Z"), "reason": format!("Made-up reason {n}.")
    });
    let fields = record.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    fs::create_dir_all(registry.plugin(SKY).join("states")).unwrap();
    fs::write(state_file(registry, n), record.to_string()).unwrap();
}

pub fn package(registry: &Registry, version: &str) -> Value {
    let record = fs::read(registry.release(SKY, version)).unwrap();
    let record: Value = serde_json::from_slice(&record).unwrap();
    record["packages"][0]["sha256"].clone()
}

pub fn revoke(registry: &Registry, n: usize, version: &str) {
    let packages = [package(registry, version)];
    let more = json!({"version": version, "packages": packages});
    decide(registry, n, "revoked", "set", more);
}
