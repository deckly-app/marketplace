//! The crates a plugin is built from, and what is known about them.

use super::outside::Outside;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// Crate name to its versions, with the source when it is not crates.io.
pub type Crates = BTreeMap<String, BTreeSet<String>>;

#[derive(Debug, Default, Serialize)]
pub struct Dependencies {
    /// Path and number of packages of each lock file.
    pub lockfiles: Vec<(String, usize)>,
    /// Crates that do not come from crates.io.
    pub other_sources: Vec<String>,
    /// Since the last published release; none when there was nothing to
    /// compare with.
    pub changes: Option<Vec<String>>,
    /// The revision of the advisory database.
    pub database: Option<String>,
}

#[derive(Deserialize)]
struct Lock {
    #[serde(default)]
    package: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
}

/// Adds the crates of a lock file to `crates`; returns how many packages it
/// has, the plugin's own included.
pub fn read(lockfile: &[u8], crates: &mut Crates) -> Result<usize, String> {
    let text = std::str::from_utf8(lockfile).map_err(|_| "it is not text")?;
    let lock: Lock = toml::from_str(text).map_err(|e| e.message().to_owned())?;
    let count = lock.package.len();
    if count == 0 {
        return Err("it lists no packages".into());
    }
    for package in lock.package {
        let version = match package.source.as_deref() {
            None => continue,
            Some(CRATES_IO) => package.version,
            Some(source) => format!("{} from {source}", package.version),
        };
        crates.entry(package.name).or_default().insert(version);
    }
    Ok(count)
}

pub fn other_sources(crates: &Crates) -> Vec<String> {
    crates
        .iter()
        .flat_map(|(name, versions)| versions.iter().map(move |v| (name, v)))
        .filter(|(_, version)| version.contains(" from "))
        .map(|(name, version)| format!("{name} {version}"))
        .collect()
}

pub fn changes(old: &Crates, new: &Crates) -> Vec<String> {
    let list = |versions: &BTreeSet<String>| {
        let versions: Vec<_> = versions.iter().map(String::as_str).collect();
        versions.join(", ")
    };
    let names: BTreeSet<_> = old.keys().chain(new.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| match (old.get(name), new.get(name)) {
            (None, Some(new)) => Some(format!("added {name} {}", list(new))),
            (Some(old), None) => Some(format!("removed {name} {}", list(old))),
            (Some(old), Some(new)) if old != new => {
                Some(format!("changed {name} {} to {}", list(old), list(new)))
            }
            _ => None,
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Audit {
    database: Database,
    lockfile: AuditedFile,
    settings: Settings,
    vulnerabilities: Vulnerabilities,
    #[serde(default)]
    warnings: BTreeMap<String, Vec<Notice>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Database {
    last_commit: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct AuditedFile {
    dependency_count: usize,
}

/// What it was told to leave out.
#[derive(Deserialize)]
struct Settings {
    target_arch: Vec<String>,
    target_os: Vec<String>,
    severity: Option<serde_json::Value>,
    ignore: Vec<String>,
}

#[derive(Deserialize)]
struct Vulnerabilities {
    found: bool,
    count: usize,
    #[serde(default)]
    list: Vec<Notice>,
}

#[derive(Deserialize)]
struct Notice {
    package: Named,
    advisory: Option<Advisory>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
    version: String,
}

#[derive(Deserialize)]
struct Advisory {
    id: String,
    title: String,
}

#[derive(Debug, Default)]
pub struct Findings {
    pub vulnerabilities: Vec<String>,
    /// Unmaintained, unsound and withdrawn crates.
    pub notices: Vec<String>,
    pub database: Option<String>,
}

/// Asks for advisories on a lock file with `packages` packages.
pub fn audit(outside: &dyn Outside, lockfile: &[u8], packages: usize) -> Result<Findings, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join("Cargo.lock");
    std::fs::write(&path, lockfile).map_err(|e| e.to_string())?;
    let report = outside.audit(&path)?;
    let audit: Audit = serde_json::from_slice(&report)
        .map_err(|e| format!("cargo-audit's answer is not as expected: {e}"))?;
    let settings = &audit.settings;
    if audit.lockfile.dependency_count != packages
        || !settings.ignore.is_empty()
        || !settings.target_arch.is_empty()
        || !settings.target_os.is_empty()
        || settings.severity.is_some()
    {
        return Err("cargo-audit did not look at all packages".into());
    }
    let found = &audit.vulnerabilities;
    if found.count != found.list.len() || found.found == found.list.is_empty() {
        return Err("cargo-audit's answer contradicts itself".into());
    }
    let line = |kind: &str, notice: &Notice| {
        let Named { name, version } = &notice.package;
        match &notice.advisory {
            Some(a) => format!("{name} {version}: {kind}{}: {}", a.id, a.title),
            None => format!("{name} {version}: {}", kind.trim_end()),
        }
    };
    Ok(Findings {
        vulnerabilities: found.list.iter().map(|v| line("", v)).collect(),
        notices: audit
            .warnings
            .iter()
            .flat_map(|(kind, list)| list.iter().map(move |n| line(&format!("{kind} "), n)))
            .collect(),
        database: audit.database.last_commit,
    })
}
