//! The emergency drill of `docs/runbook.md`: a harmful release is suspended
//! and revoked, the signer is stolen and replaced, and a repaired release goes
//! out, with clients that look before, between and after. The registry, host
//! and clients are temporary folders. The keys are made up on the spot and
//! exist only in memory.
//!
//! ```sh
//! cargo test -p deckly-registry --test drill -- --nocapture --test-threads 1
//! ```
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod http;
mod submitted;

use common::*;
use deckly_catalog::Host;
use deckly_registry::Authorization::IndependentReview;
use deckly_registry::publish::Publication;
use deckly_trust::testing::{Authority, Edition, Files, TestKey};
use deckly_trust::{Fresh, Snapshot, Store, TrustRoot};
use http::Server;
use serde_json::{Value, json};
use std::cell::Cell;
use std::fs;
use std::time::{Duration, SystemTime};
use submitted::*;
use tempfile::TempDir;

/// The releases of Sample Sky: a good one, the harmful one, the repair.
const GOOD: &str = "0.0.1";
const HARMFUL: &str = "0.0.2";
const REPAIRED: &str = "0.0.4";

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

thread_local! {
    static AHEAD: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

fn clock() -> SystemTime {
    SystemTime::now() + AHEAD.get()
}

fn host() -> Host {
    Host {
        target: "x86_64-pc-windows-msvc".into(),
        session: None,
        deckly: "0.0.6".parse().unwrap(),
        protocol: 1,
    }
}

/// The registry with its host folder `site`, and all keys.
struct Market {
    submission: Submission,
    authority: Authority,
    records: usize,
}

impl Market {
    fn new() -> Self {
        Self {
            submission: Submission::good().open(),
            authority: Authority::new().unwrap(),
            records: 0,
        }
    }

    fn registry(&self) -> &Registry {
        &self.submission.registry
    }

    /// A maintainer's record about Sample Sky. The author's branch gets it
    /// too, as when it is brought up to date.
    fn decide(&mut self, state: &str, change: &str) {
        self.records += 1;
        for registry in [&self.submission.registry, &self.submission.submitted] {
            decide(registry, self.records, state, change, json!({}));
        }
    }

    fn revoke(&mut self, version: &str) {
        self.records += 1;
        for registry in [&self.submission.registry, &self.submission.submitted] {
            revoke(registry, self.records, version);
        }
    }

    /// Signs the generated folder `out` as this generation into `signed-<out>`.
    fn sign(&self, generation: u64, out: &str) -> String {
        let files = sign(&self.authority, &self.edition(generation, out));
        let signed = format!("signed-{out}");
        write_tree(&self.registry().out(&signed), &files);
        signed
    }

    fn edition(&self, generation: u64, out: &str) -> Edition {
        let read = |name| fs::read(self.registry().out(out).join(name)).unwrap();
        let mut edition = Edition::new(generation, &read("catalog.json"));
        edition.revocations = read("revocations.json");
        edition
    }

    /// Generates after `previous`, signs and publishes with the real tools.
    fn publish(&self, generation: u64, previous: &str, out: &str) {
        self.registry().generate_after(previous, out).success();
        let signed = self.sign(generation, out);
        self.registry().publish(out, &signed, "site").success();
    }

    /// Another host folder: a copy of `site` with these files put over it.
    fn fork(&self, name: &str, files: &Files) {
        copy(&self.registry().out("site"), &self.registry().out(name));
        write_tree(&self.registry().out(name), files);
    }

    /// The catalog and revocations that the host `site` serves, under the
    /// names that `--previous` needs. Found like in the runbook.
    fn served(&self, site: &str, out: &str) {
        let site = self.registry().out(site);
        let signed = |path: String| -> Value {
            let document = fs::read(site.join("trust").join(path)).unwrap();
            serde_json::from_slice::<Value>(&document).unwrap()["signed"].clone()
        };
        let snapshot = &signed("timestamp.json".into())["meta"]["snapshot.json"]["version"];
        let snapshot = signed(format!("{snapshot}.snapshot.json"));
        let mut files = Files::new();
        for (role, file) in [
            ("catalog-publisher", "catalog.json"),
            ("revocations", "revocations.json"),
        ] {
            let version = &snapshot["meta"][format!("{role}.json")]["version"];
            let role = signed(format!("{version}.{role}.json"));
            let hash = role["targets"][file]["hashes"]["sha256"].as_str().unwrap();
            let bytes = fs::read(site.join(format!("{hash}.{file}"))).unwrap();
            files.insert(file.into(), bytes);
        }
        write_tree(&self.registry().out(out), &files);
    }
}

fn sign(authority: &Authority, edition: &Edition) -> Files {
    authority.publish(edition).unwrap()
}

/// A Deckly with its state folder. Every call opens it anew, as after a
/// restart.
struct Client {
    dir: TempDir,
    root: Vec<u8>,
}

impl Client {
    fn new(market: &Market) -> Self {
        Self {
            dir: TempDir::new().unwrap(),
            root: market.authority.first_root().to_vec(),
        }
    }

    fn store(&self) -> Store {
        let root = TrustRoot::test(&self.root).unwrap();
        Store::new(self.dir.path().join("marketplace"), root).with_clock(clock)
    }

    /// Reads the host folder `site` over HTTP.
    fn refresh(&self, market: &Market, site: &str) -> Result<Fresh, String> {
        let server = Server::start(&market.registry().out(site));
        self.store().refresh(|path| http::get(server.addr, path))
    }

    #[track_caller]
    fn refuses(&self, market: &Market, site: &str, problem: &str) {
        let result = self.refresh(market, site);
        let result = result.map(|fresh| fresh.snapshot().generation());
        assert!(
            result.as_ref().is_err_and(|e| e.contains(problem)),
            "expected {problem:?}, got {result:?}"
        );
    }

    /// What it knows after a restart without a network.
    #[track_caller]
    fn offline(&self) -> Snapshot {
        self.store().cached().unwrap().unwrap()
    }
}

/// Whether copies of these packages are blocked.
fn blocked<const N: usize>(snapshot: &Snapshot, packages: [&str; N]) -> [bool; N] {
    packages.map(|package| snapshot.revocations().of(package).is_some())
}

/// The version of Sample Sky that is offered, if any.
fn offered(snapshot: &Snapshot) -> Option<String> {
    let offer = snapshot.catalog().update(SKY, &host())?;
    Some(offer.release.version.to_string())
}

#[test]
fn the_emergency_drill() {
    let mut market = Market::new();
    let sky = |market: &Market, version| {
        let package = package(market.registry(), version);
        package.as_str().unwrap().to_owned()
    };
    let (good, harmful) = (sky(&market, GOOD), sky(&market, HARMFUL));
    let packages = [good.as_str(), harmful.as_str()];

    println!("1. A good catalog is published. A client installs {HARMFUL}.");
    market.registry().generate("one").success();
    let signed = market.sign(1, "one");
    market.registry().publish("one", &signed, "site").success();
    let user = Client::new(&market);
    // Reads this one, and is then off until the end.
    let away = Client::new(&market);
    away.refresh(&market, "site").unwrap();
    let first = user.refresh(&market, "site").unwrap();
    let copy_of_user = first.snapshot().catalog().update(SKY, &host()).unwrap();
    assert_eq!(copy_of_user.release.version.to_string(), HARMFUL);
    let installing = first.authorize(&copy_of_user).unwrap();
    installing.check().unwrap();
    assert_eq!(blocked(first.snapshot(), packages), [false, false]);
    market.fork("site-one", &Files::new());

    println!("2. A private report: the plugin is suspended. Copies go on, installs stop.");
    market.decide("suspended", "set");
    market.publish(2, "one", "two");
    let fresh = user.refresh(&market, "site").unwrap();
    assert_eq!(blocked(fresh.snapshot(), packages), [false, false]);
    assert_eq!(offered(fresh.snapshot()), None);
    let error = fresh.authorize_update(&copy_of_user).unwrap_err();
    assert!(error.contains("is suspended"), "{error}");
    assert!(installing.check().is_err());

    println!("3. Confirmed: {HARMFUL} is revoked, the suspension ends. {GOOD} is offered.");
    market.revoke(HARMFUL);
    market.decide("suspended", "lift");
    market.publish(3, "two", "three");
    let fresh = user.refresh(&market, "site").unwrap();
    let error = fresh.authorize_update(&copy_of_user).unwrap_err();
    assert!(error.contains("0.0.2 is revoked"), "{error}");
    let other = fresh.snapshot().catalog().update(SKY, &host()).unwrap();
    assert_eq!(other.release.version.to_string(), GOOD);
    fresh.authorize(&other).unwrap();
    let dice = fresh.snapshot().catalog().search("dice", &host()).remove(0);
    let honest_dice = dice.package.sha256.clone();
    fresh.authorize(&dice).unwrap();

    println!("   Offline after a restart, and when offered the old publication: the same.");
    assert_eq!(blocked(&user.offline(), packages), [false, true]);
    user.refuses(&market, "site-one", "version");
    assert_eq!(blocked(&user.offline(), packages), [false, true]);
    let backup = tree(&market.registry().out("site"));

    println!("4. A thief has the signer's key and drops the revocation.");
    let thief = market.authority.clone();
    let without = market.edition(4, "one");
    market.fork("thief-drops", &sign(&thief, &without));
    user.refuses(
        &market,
        "thief-drops",
        "the revocation of com.example.sky 0.0.2 is missing",
    );
    assert_eq!(blocked(&user.offline(), packages), [false, true]);
    println!("   GAP: clients that never saw the revocation are offered {HARMFUL}.");
    let deceived = Client::new(&market);
    for client in [&away, &deceived] {
        let fresh = client.refresh(&market, "thief-drops").unwrap();
        assert_eq!(blocked(fresh.snapshot(), packages), [false, false]);
        assert_eq!(offered(fresh.snapshot()).as_deref(), Some(HARMFUL));
        let offer = fresh.snapshot().catalog().update(SKY, &host()).unwrap();
        fresh.authorize(&offer).unwrap();
    }

    println!("   The thief keeps it, revokes {GOOD} too, and lists a package of their own.");
    market.registry().generate_after("three", "thief").success();
    let evil_dice = "0".repeat(64);
    let mut evil = market.edition(u64::MAX, "thief");
    let catalog = String::from_utf8(evil.catalog).unwrap();
    assert!(catalog.contains(&honest_dice));
    evil.catalog = catalog.replace(&honest_dice, &evil_dice).into_bytes();
    let mut list: Value = serde_json::from_slice(&evil.revocations).unwrap();
    let mut wrong = list["revocations"][0].clone();
    wrong["version"] = GOOD.into();
    wrong["packages"] = json!([good]);
    list["revocations"].as_array_mut().unwrap().push(wrong);
    evil.revocations = serde_json::to_vec(&list).unwrap();
    // The thief has the host too, and needs no tool of ours.
    let evil = sign(&thief, &evil);
    write_tree(&market.registry().out("site"), &evil);
    let robbed = user.refresh(&market, "site").unwrap();
    assert_eq!(blocked(robbed.snapshot(), packages), [true, true]);
    let good_offer = robbed.snapshot().catalog().update(SKY, &host()).unwrap();
    assert_eq!(good_offer.release.version.to_string(), GOOD);
    let error = robbed.authorize(&good_offer).unwrap_err();
    assert!(error.contains("0.0.1 is revoked"), "{error}");
    let evil_offer = robbed.snapshot().catalog().search("dice", &host());
    assert_eq!(evil_offer[0].package.sha256, evil_dice);
    let evil_install = robbed.authorize(&evil_offer[0]).unwrap();
    evil_install.check().unwrap();
    assert_eq!(blocked(&user.offline(), packages), [true, true]);

    println!("5. The host is restored. It alone does not help who saw the thief's files.");
    market.fork("site-thief", &Files::new());
    fs::remove_dir_all(market.registry().out("site")).unwrap();
    write_tree(&market.registry().out("site"), &backup);
    user.refuses(&market, "site", "version");
    assert_eq!(blocked(&user.offline(), packages), [true, true]);

    println!("6. The offline root names a new signer. The registry decides what is revoked.");
    market.authority.publisher = TestKey::new().unwrap();
    market.authority.issue_root().unwrap();
    // The served files tell whether the records are complete.
    market.served("site", "last-good");
    market.served("site-thief", "from-thief");
    market
        .registry()
        .generate_after("from-thief", "four")
        .refused("com.example.sky 0.0.1 is published as revoked, but its record");
    market
        .registry()
        .generate_after("last-good", "four")
        .success();
    let signed = market.sign(4, "four");

    println!("   The publication stops between the root and the timestamp.");
    let out = |name: &str| market.registry().out(name);
    let files = tree(&out(&signed));
    let publication = Publication::prepare(&out("four"), &files, &out("site")).unwrap();
    let steps = publication.uploads().len();
    assert_eq!(publication.uploads()[steps - 2].path, "trust/2.root.json");
    publication.stop_after(steps - 1).unwrap();
    user.refuses(&market, "site", "ignature");
    // It has the new root now: the thief can authorize nothing any more, but
    // what they revoked stays blocked until a complete refresh.
    assert!(evil_install.check().is_err());
    assert_eq!(blocked(&user.offline(), packages), [true, true]);
    Client::new(&market).refuses(&market, "site", "ignature");

    println!("   The same command again completes it.");
    market.registry().publish("four", &signed, "site").success();
    let again = market.registry().publish("four", &signed, "site").success();
    assert_eq!(again, "published: 0 new files\n");

    println!("7. All clients agree: {HARMFUL} is blocked, {GOOD} is not and is offered.");
    let mut later = market.edition(u64::MAX, "one");
    later.expires += 20 * DAY;
    let mut later = sign(&thief, &later);
    let root = "trust/2.root.json";
    later.insert(root.into(), files[root].clone());
    market.fork("thief-later", &later);
    let new = Client::new(&market);
    let clients = [&user, &away, &deceived, &new];
    for client in clients {
        let fresh = client.refresh(&market, "site").unwrap();
        assert_eq!(fresh.snapshot().generation(), 4);
        assert_eq!(blocked(fresh.snapshot(), packages), [false, true]);
        assert!(fresh.authorize_update(&copy_of_user).is_err());
        assert_eq!(offered(fresh.snapshot()).as_deref(), Some(GOOD));
        assert!(fresh.authorize(&evil_offer[0]).is_err());
        let dice = fresh.snapshot().catalog().search("dice", &host()).remove(0);
        assert_eq!(dice.package.sha256, honest_dice);
        fresh.authorize(&dice).unwrap();
        // The thief's package stops nobody who already has it.
        assert_eq!(blocked(fresh.snapshot(), [&evil_dice]), [false]);

        for old in ["site-one", "thief-drops", "site-thief", "thief-later"] {
            client.refuses(&market, old, "ignature");
        }
        assert_eq!(client.offline().generation(), 4);
        assert_eq!(blocked(&client.offline(), packages), [false, true]);
    }
    println!("   GAP: a copy of the thief's own package is not blocked by any of this.");

    println!("8. The repaired {REPAIRED} is reviewed, published and offered.");
    let submission = &market.submission;
    let approved = submission.approve(&submission.request(IndependentReview));
    merge(market.registry(), &approved.unwrap());
    market.publish(5, "four", "five");
    for client in clients {
        let fresh = client.refresh(&market, "site").unwrap();
        assert_eq!(offered(fresh.snapshot()).as_deref(), Some(REPAIRED));
        let offer = fresh.snapshot().catalog().update(SKY, &host()).unwrap();
        fresh.authorize_update(&offer).unwrap().check().unwrap();
        let repaired = offer.package.sha256.as_str();
        assert_eq!(blocked(fresh.snapshot(), packages), [false, true]);
        assert_eq!(blocked(fresh.snapshot(), [repaired]), [false]);
    }

    println!("   Offline for 400 days: {HARMFUL} is still blocked, and nothing is installed.");
    AHEAD.set(400 * DAY);
    for client in clients {
        assert_eq!(blocked(&client.offline(), packages), [false, true]);
        client.refuses(&market, "site", "expired");
        assert_eq!(blocked(&client.offline(), packages), [false, true]);
    }
}

/// The three ways to lose a revocation that the drill does not go through.
/// They hold today: `docs/runbook.md` says so. When one is closed, this test
/// fails, and that page has to change with it.
#[test]
fn known_gaps() {
    let mut market = Market::new();
    market.registry().generate("before").success();
    market.revoke(HARMFUL);
    market.registry().generate("one").success();
    let signed = market.sign(1, "one");
    market.registry().publish("one", &signed, "site").success();
    let harmful = package(market.registry(), HARMFUL);
    let harmful = harmful.as_str().unwrap();
    let client = Client::new(&market);
    client.refresh(&market, "site").unwrap();
    let thief = market.authority.clone();
    let without = sign(&thief, &market.edition(2, "before"));
    market.fork("thief", &without);
    client.refuses(&market, "thief", "is missing");

    println!("GAP: a client whose saved catalog is damaged accepts a list without it.");
    let saved = client.dir.path().join("marketplace/accepted.json");
    fs::write(&saved, "{").unwrap();
    assert!(client.store().cached().is_err());
    let fresh = client.refresh(&market, "thief").unwrap();
    assert_eq!(blocked(fresh.snapshot(), [harmful]), [false]);

    println!("GAP: a new client that is not shown the new root believes the thief.");
    market.authority.publisher = TestKey::new().unwrap();
    market.authority.issue_root().unwrap();
    let fresh = Client::new(&market).refresh(&market, "thief").unwrap();
    assert_eq!(blocked(fresh.snapshot(), [harmful]), [false]);

    println!("GAP: `publish` lets a new signer forget it. Only `generate --previous` does not.");
    let states = market.registry().plugin(SKY).join("states");
    fs::remove_dir_all(states).unwrap();
    market
        .registry()
        .generate_after("one", "two")
        .refused("com.example.sky 0.0.2 is published as revoked, but its record");
    market.registry().generate("two").success();
    let known = Client::new(&market);
    known.refresh(&market, "site").unwrap();
    let signed = market.sign(2, "two");
    market.registry().publish("two", &signed, "site").success();
    let fresh = known.refresh(&market, "site").unwrap();
    assert_eq!(blocked(fresh.snapshot(), [harmful]), [false]);
}
