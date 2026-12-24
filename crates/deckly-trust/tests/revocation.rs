//! Unlisting, deprecation, suspension and revocation, from the maintainers'
//! records to a client. Everything is signed with disposable keys.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_catalog::{Catalog, Host};
use deckly_trust::Snapshot;
use deckly_trust::testing::{Authority, Edition, Files, TestKey};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const SKY: &str = "com.example.sky";
/// Its published releases.
const FIRST: &str = "0.0.1";
const SECOND: &str = "0.0.2";

fn host() -> Host {
    Host {
        target: "x86_64-pc-windows-msvc".into(),
        session: None,
        deckly: "0.0.6".parse().unwrap(),
        protocol: 1,
    }
}

/// A copy of the fixture registry, and the keys that sign what it generates.
struct Market {
    dir: TempDir,
    authority: Authority,
    records: usize,
    generation: u64,
}

impl Market {
    fn new() -> Self {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/registry");
        let dir = TempDir::new().unwrap();
        copy(&fixture, &dir.path().join("registry"));
        Self {
            dir,
            authority: Authority::new().unwrap(),
            records: 0,
            generation: 0,
        }
    }

    /// Records a decision about Sample Sky.
    fn decide(&mut self, state: &str, change: &str, more: Value) {
        self.records += 1;
        let mut record = json!({
            "id": SKY, "state": state, "change": change, "account": 11,
            "at": format!("2026-02-0{}T10:00:00Z", self.records),
            "reason": format!("Made-up reason {}.", self.records)
        });
        let fields = record.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        let folder = self.dir.path().join("registry/plugins").join(SKY);
        fs::create_dir_all(folder.join("states")).unwrap();
        let file = folder.join(format!("states/{}.json", self.records));
        fs::write(file, record.to_string()).unwrap();
    }

    fn revoke(&mut self, version: &str) {
        let packages = [package(version)];
        self.decide(
            "revoked",
            "set",
            json!({"version": version, "packages": packages}),
        );
    }

    /// The next generation, as the generator writes it.
    fn edition(&mut self) -> Edition {
        self.generation += 1;
        let out = self.dir.path().join(format!("out-{}", self.generation));
        let snapshot = deckly_registry::load(&self.dir.path().join("registry")).unwrap();
        deckly_registry::write(&snapshot, &out).unwrap();
        let mut next = edition(
            self.generation,
            &fs::read(out.join("catalog.json")).unwrap(),
        );
        next.revocations = fs::read(out.join("revocations.json")).unwrap();
        next
    }

    fn publish(&mut self) -> Files {
        let edition = self.edition();
        self.authority.publish(&edition).unwrap()
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let place = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &place);
        } else {
            fs::copy(&path, &place).unwrap();
        }
    }
}

/// The SHA-256 of the only package of this release of Sample Sky: what a
/// client remembers about an installed copy.
fn package(version: &str) -> String {
    let catalog = Catalog::parse(&fixture()).unwrap();
    let sky = catalog.listings.iter().find(|l| l.id == SKY).unwrap();
    let mut releases = sky.releases.iter();
    let release = releases.find(|r| r.version.to_string() == version).unwrap();
    assert_eq!(release.packages.len(), 1);
    release.packages[0].sha256.clone()
}

fn blocked(snapshot: &Snapshot, version: &str) -> bool {
    snapshot.revocations().of(&package(version)).is_some()
}

fn shown(snapshot: &Snapshot) -> bool {
    let offers = snapshot.catalog().search("sky", &host());
    offers.iter().any(|o| o.listing.id == SKY)
}

/// The three states of a listing never block a copy that a user has.
#[test]
fn only_a_revocation_blocks_installed_copies() {
    let mut market = Market::new();
    let client = Client::new(&market.authority);
    let saved = client.refresh(&market.publish()).unwrap();
    let offer = saved.snapshot().catalog().update(SKY, &host()).unwrap();
    assert_eq!(offer.release.version.to_string(), SECOND);
    let intact = |snapshot: &Snapshot| {
        assert!(!blocked(snapshot, FIRST) && !blocked(snapshot, SECOND));
        assert_eq!(snapshot.revocations().revocations, []);
    };

    // Unlisted: not shown, not installed, but updated.
    market.decide("unlisted", "set", json!({}));
    let fresh = client.refresh(&market.publish()).unwrap();
    intact(fresh.snapshot());
    assert!(!shown(fresh.snapshot()));
    let error = fresh.authorize(&offer).unwrap_err();
    assert!(error.contains("no longer listed"), "{error}");
    fresh.authorize_update(&offer).unwrap().check().unwrap();
    let update = fresh.snapshot().catalog().update(SKY, &host()).unwrap();
    assert_eq!(update.release.version.to_string(), SECOND);
    market.decide("unlisted", "lift", json!({}));

    // Deprecated: shown with the reason and a replacement, and installed.
    market.decide(
        "deprecated",
        "set",
        json!({"replacement": "com.example.dice"}),
    );
    let fresh = client.refresh(&market.publish()).unwrap();
    intact(fresh.snapshot());
    assert!(shown(fresh.snapshot()));
    let current = fresh.snapshot().catalog().update(SKY, &host()).unwrap();
    let deprecated = current.listing.deprecated.as_ref().unwrap();
    assert_eq!(deprecated.reason, "Made-up reason 3.");
    assert_eq!(deprecated.replacement.as_deref(), Some("com.example.dice"));
    fresh.authorize(&offer).unwrap();
    fresh.authorize_update(&offer).unwrap();

    // Suspended: shown with the reason, neither installed nor updated.
    market.decide("suspended", "set", json!({}));
    let fresh = client.refresh(&market.publish()).unwrap();
    intact(fresh.snapshot());
    assert!(!shown(fresh.snapshot()));
    let catalog = fresh.snapshot().catalog();
    let [(withheld, release)] = catalog.search_suspended("sky", &host())[..] else {
        panic!("not shown as suspended");
    };
    assert_eq!(withheld.reason, "Made-up reason 4.");
    assert_eq!(release.version.to_string(), SECOND);
    assert!(catalog.update(SKY, &host()).is_none());
    for refused in [fresh.authorize(&offer), fresh.authorize_update(&offer)] {
        let error = refused.unwrap_err();
        assert!(error.contains("is suspended: Made-up reason 4."), "{error}");
    }

    // Lifted: as before, and still deprecated.
    market.decide("suspended", "lift", json!({}));
    let fresh = client.refresh(&market.publish()).unwrap();
    intact(fresh.snapshot());
    assert!(shown(fresh.snapshot()));
    fresh.authorize(&offer).unwrap();
}

/// A suspension that is published ends a permission from before.
#[test]
fn a_suspension_ends_an_authorization_that_was_given_before() {
    let mut market = Market::new();
    let client = Client::new(&market.authority);
    let fresh = client.refresh(&market.publish()).unwrap();
    let offer = fresh.snapshot().catalog().update(SKY, &host()).unwrap();
    let allowed = fresh.authorize_update(&offer).unwrap();
    allowed.check().unwrap();
    market.decide("suspended", "set", json!({}));
    client.refresh(&market.publish()).unwrap();
    assert!(allowed.check().is_err());
}

/// The test revocation of one exact release.
#[test]
fn a_revoked_release_is_blocked_and_the_others_stay_eligible() {
    let mut market = Market::new();
    let client = Client::new(&market.authority);
    let before = market.publish();
    let old = client.refresh(&before).unwrap();
    let catalog = old.snapshot().catalog();
    let revoked = catalog.update(SKY, &host()).unwrap();
    assert_eq!(revoked.release.version.to_string(), SECOND);

    market.revoke(SECOND);
    let after = market.publish();
    let fresh = client.refresh(&after).unwrap();
    assert!(blocked(fresh.snapshot(), SECOND) && !blocked(fresh.snapshot(), FIRST));
    let found = fresh.snapshot().revocations().of(&package(SECOND)).unwrap();
    assert_eq!(
        (found.id.as_str(), found.version.to_string()),
        (SKY, SECOND.into())
    );
    assert_eq!(found.reason, "Made-up reason 1.");
    for refused in [fresh.authorize(&revoked), fresh.authorize_update(&revoked)] {
        let error = refused.unwrap_err();
        assert!(error.contains("0.0.2 is revoked: Made-up"), "{error}");
    }
    // The release before is offered instead, and other plugins as always.
    let other = fresh.snapshot().catalog().update(SKY, &host()).unwrap();
    assert_eq!(other.release.version.to_string(), FIRST);
    fresh.authorize(&other).unwrap().check().unwrap();
    let dice = fresh.snapshot().catalog().search("dice", &host());
    fresh.authorize(&dice[0]).unwrap();

    // Without a network, and after a restart: `cached` opens the folder anew.
    assert!(blocked(&client.cached(), SECOND) && !blocked(&client.cached(), FIRST));

    // The host offers the snapshot from before.
    client.refuses(&before, "version");
    assert!(blocked(&client.cached(), SECOND) && !blocked(&client.cached(), FIRST));

    // And long after the snapshot has expired.
    set_clock_ahead(400 * DAY);
    assert!(client.refresh(&after).is_err());
    assert!(blocked(&client.cached(), SECOND) && !blocked(&client.cached(), FIRST));
}

/// A newer, correctly signed publication without the revocation, as a
/// mistake or a stolen signer's key could make it.
#[test]
fn a_signer_cannot_take_a_revocation_back() {
    let mut market = Market::new();
    let client = Client::new(&market.authority);
    let nothing_revoked = market.edition().revocations;
    market.revoke(SECOND);
    client.refresh(&market.publish()).unwrap();

    let mut without = market.edition();
    without.revocations = nothing_revoked;
    let host = market.authority.publish(&without).unwrap();
    client.refuses(&host, "the revocation of com.example.sky 0.0.2 is missing");
    assert!(blocked(&client.cached(), SECOND));

    // More of them are fine, and so is the same list again.
    market.revoke(FIRST);
    let fresh = client.refresh(&market.publish()).unwrap();
    assert!(blocked(fresh.snapshot(), FIRST) && blocked(fresh.snapshot(), SECOND));

    // The offline root names another signer: what the old one revoked, maybe
    // a thief, counts only if the new one says so too.
    market.authority.publisher = TestKey::new().unwrap();
    market.authority.issue_root().unwrap();
    without.generation = 9;
    without.revision = 9;
    let host = market.authority.publish(&without).unwrap();
    let fresh = client.refresh(&host).unwrap();
    assert!(!blocked(fresh.snapshot(), SECOND));
}

/// The catalog alone is not enough: a client could not know what to block.
#[test]
fn a_snapshot_without_exactly_one_list_of_revocations_is_refused() {
    let mut market = Market::new();
    let client = Client::new(&market.authority);
    let edition = market.edition();
    type Change = fn(&mut Authority);
    let cases: [(&str, Change); 3] = [
        ("exactly one revocations", |a| a.revocation_paths.clear()),
        ("revocations may sign more than", |a| {
            a.revocation_paths.push("catalog.json".into());
        }),
        ("revocations.json is also signed by another role", |a| {
            a.other_roles = vec![("other".into(), vec!["revocations.json".into()])];
        }),
    ];
    for (problem, change) in cases {
        let mut authority = market.authority.clone();
        change(&mut authority);
        client.refuses(&authority.publish(&edition).unwrap(), problem);
    }
    let mut unreadable = edition.clone();
    unreadable.revocations = br#"{"format":2,"revocations":[]}"#.to_vec();
    let host = market.authority.publish(&unreadable).unwrap();
    Client::new(&market.authority).refuses(&host, "format 2 is not supported");
}
