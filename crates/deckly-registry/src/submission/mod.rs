//! Checks one submitted release against the registry and writes one report.
//!
//! `registry` is a trusted checkout: ownership, published releases and the
//! approved builders come from there. `submitted` is a checkout of the
//! proposal and is only read. No submitted code is built or started.

mod archive;
mod checks;
mod dependencies;
mod diff;
mod github;
mod outside;
mod report;

pub use outside::{BYTES, Failure, JSON, Live, Outside, RAW};
pub use report::{Check, Finding, MARKER, Report, Status};

use crate::read;
use crate::record::{self, Review};
use checks::Checker;
use report::Facts;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// The maintainers' decisions that a check relies on, next to `plugins` in
/// the trusted registry.
pub const POLICY_FILE: &str = "policy.json";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    /// `owner/repository/.github/workflows/<file>.yml@<full commit>`.
    builders: Vec<String>,
    /// Confirmed publishers by publisher ID.
    publishers: BTreeMap<String, Publisher>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Publisher {
    /// GitHub's number of the account that owns the publisher's
    /// repositories. A name can change hands, the number cannot.
    account: u64,
    /// Other accounts that may submit for it, such as members of an
    /// organization.
    #[serde(default)]
    submitters: Vec<u64>,
    /// May have the Deckly badge and `com.deckly.*` IDs.
    #[serde(default)]
    deckly: bool,
}

/// Checks the one release that `submitted` proposes. `submitter` is the
/// number of the GitHub account that proposes it. An error means that the
/// trusted registry itself is not usable.
pub fn check(
    registry: &Path,
    submitted: &Path,
    submitter: u64,
    outside: &dyn Outside,
) -> Result<Report, String> {
    crate::load(registry).map_err(|p| format!("the registry is not valid: {}", p.join("; ")))?;
    let policy: Policy = read::json(&registry.join(POLICY_FILE))
        .map_err(|e| format!("the registry's {POLICY_FILE}: {e}"))?;
    if policy.builders.is_empty() {
        return Err(format!("the registry's {POLICY_FILE} approves no builder"));
    }

    let changes = match read::folder(submitted).and_then(|()| diff::changes(registry, submitted)) {
        Ok(changes) => changes,
        Err(e) => {
            let mut report = Report::new(deckly_catalog::sha256(b""));
            report.block(Check::Record, format!("the submission: {e}"));
            return Ok(report.close());
        }
    };
    let digest = serde_json::to_vec(&changes).map_err(|e| e.to_string())?;
    let mut report = Report::new(deckly_catalog::sha256(&digest));

    let candidates: Vec<_> = changes.iter().filter_map(|c| candidate(&c.path)).collect();
    let &[(id, version)] = candidates.as_slice() else {
        report.block(
            Check::Record,
            format!(
                "a submission has one release record, plugins/<id>/releases/<version>.json; \
                 this one adds or changes {}",
                candidates.len()
            ),
        );
        return Ok(report.close());
    };
    let folder = format!("plugins/{id}");
    for change in &changes {
        let own = change
            .path
            .strip_prefix(&folder)
            .and_then(|path| path.strip_prefix('/'));
        let expected = own.is_some_and(|path| {
            path == "plugin.json"
                || path == format!("releases/{version}.json")
                || path.starts_with("media/")
        });
        if change.sha256.is_none() {
            report.block(
                Check::Record,
                format!("{}: removed, or not a regular file", change.path),
            );
        } else if !expected {
            report.block(
                Check::Record,
                format!("{}: does not belong to the release", change.path),
            );
        }
    }
    if let Err(problems) = crate::load(submitted) {
        for problem in problems {
            report.block(Check::Record, problem);
        }
        return Ok(report.close());
    }

    // Both checkouts passed the registry's own checks.
    let (old, new) = (registry.join(&folder), submitted.join(&folder));
    let records = read::json(&new.join("plugin.json")).and_then(|plugin| {
        let path = new.join("releases").join(format!("{version}.json"));
        Ok((plugin, read::json(&path)?))
    });
    let (plugin, release): (record::Plugin, record::Release) = match records {
        Ok(records) => records,
        Err(e) => {
            report.block(Check::Record, e);
            return Ok(report.close());
        }
    };
    report.id = Some(plugin.id.clone());
    report.version = Some(release.version.to_string());

    let (known, published) = published(&old)?;
    let mut checker = Checker {
        report,
        facts: Facts {
            submitter,
            ..Facts::default()
        },
        outside,
        policy: &policy,
        plugin: &plugin,
        release: &release,
        // The newest one: it is what users have now.
        last: published
            .iter()
            .filter(|r| r.review == Review::Approved)
            .max_by(|a, b| a.version.cmp(&b.version)),
    };
    let others = others(registry, id)?;
    checker.record(&published);
    checker.publisher(known.as_ref(), &others);
    checker.license();
    let new_media: Vec<_> = changes
        .iter()
        .filter_map(|c| c.path.strip_prefix(&folder)?.strip_prefix("/media/"))
        .collect();
    checker.images(&new.join("media"), &new_media);
    checker.packages();
    checker.access();
    checker.dependencies();
    Ok(checker.close())
}

/// Plugin ID and version of a release record's path.
fn candidate(path: &str) -> Option<(&str, &str)> {
    let (id, file) = path.strip_prefix("plugins/")?.split_once("/releases/")?;
    let version = file.strip_suffix(".json")?;
    (!id.contains('/') && !version.contains('/')).then_some((id, version))
}

/// The plugin as the trusted registry has it, with all its releases.
fn published(folder: &Path) -> Result<(Option<record::Plugin>, Vec<record::Release>), String> {
    if !folder.exists() {
        return Ok((None, Vec::new()));
    }
    let plugin = read::json(&folder.join("plugin.json"))?;
    let releases = read::entries(
        &folder.join("releases"),
        deckly_catalog::limits::MAX_RELEASES,
    )?
    .iter()
    .map(|path| read::json(path))
    .collect::<Result<_, _>>()?;
    Ok((Some(plugin), releases))
}

/// ID and publisher ID of all other plugins in the trusted registry.
fn others(registry: &Path, id: &str) -> Result<Vec<(String, String)>, String> {
    let plugins = read::entries(
        &registry.join("plugins"),
        deckly_catalog::limits::MAX_LISTINGS,
    )?;
    let mut others = Vec::new();
    for dir in plugins {
        let plugin: record::Plugin = read::json(&dir.join("plugin.json"))?;
        if plugin.id != id {
            others.push((plugin.id, plugin.publisher.id));
        }
    }
    Ok(others)
}

/// Writes `report.md` and `report.json` into the folder `out`, replacing
/// the ones of an earlier run.
pub fn write(report: &Report, out: &Path) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(report).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for (name, bytes) in [
        ("report.md", report.markdown().into_bytes()),
        ("report.json", json),
    ] {
        let path = out.join(name);
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}
