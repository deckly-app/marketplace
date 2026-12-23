//! What allows a new install, and what does not.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_catalog::Host;
use deckly_trust::testing::{Authority, TestKey};
use std::time::{Duration, SystemTime};

fn host() -> Host {
    Host {
        target: "x86_64-pc-windows-msvc".into(),
        session: None,
        deckly: "0.0.6".parse().unwrap(),
        protocol: 1,
    }
}

#[test]
fn a_fresh_snapshot_authorizes_what_it_lists() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let files = authority.publish(&edition(1, &fixture())).unwrap();
    let fresh = client.refresh(&files).unwrap();

    // Found in the saved catalog, then checked with the host.
    let cached = client.cached();
    let offers = cached.catalog().search("sky", &host());
    let authorization = fresh.authorize(&offers[0]).unwrap();
    authorization.check().unwrap();
    assert_eq!(authorization.plugin(), "com.example.sky");
    assert_eq!(authorization.publisher().id, "example-sky-labs");
    assert_eq!(authorization.release().version.to_string(), "0.0.2");
    assert_eq!(authorization.package().bytes, 1_300_000);
    assert_eq!(
        authorization.package().sha256,
        "e2579a10ced8a6c6b4798d670b9f655f4cf9f591f5c50e15481a11ffa2ec1fef"
    );
}

/// The user looked at a saved listing that the current catalog changed.
#[test]
fn an_offer_that_is_no_longer_listed_is_not_authorized() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let files = authority.publish(&edition(1, &fixture())).unwrap();
    client.refresh(&files).unwrap();
    let cached = client.cached();
    let offer = cached.catalog().search("sky", &host()).remove(0);

    let text = String::from_utf8(fixture()).unwrap();
    for (generation, catalog) in [
        (2, empty()),
        // Another package, and another publisher.
        (3, text.replace("e2579a10", "00000000").into_bytes()),
        (4, text.replace("example-sky-labs", "somebody").into_bytes()),
    ] {
        assert_ne!(catalog, fixture());
        let files = authority.publish(&edition(generation, &catalog)).unwrap();
        let fresh = client.refresh(&files).unwrap();
        let error = fresh.authorize(&offer).unwrap_err();
        assert!(error.contains("com.example.sky 0.0.2"), "{error}");
    }
}

#[test]
fn an_expired_snapshot_is_browsed_but_authorizes_nothing() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let mut short = edition(1, &fixture());
    let lifetime = Duration::from_secs(3);
    short.expires = SystemTime::now() + lifetime;
    let files = authority.publish(&short).unwrap();
    let fresh = client.refresh(&files).unwrap();
    let offer = fresh.snapshot().catalog().search("sky", &host()).remove(0);
    let authorization = fresh.authorize(&offer).unwrap();
    authorization.check().unwrap();

    // Move the wall clock back before the first expiry check. Only
    // running time can end this authorization.
    set_clock_behind(HOUR);
    std::thread::sleep(lifetime);
    assert!(authorization.check().unwrap_err().contains("expired"));
    assert!(fresh.authorize(&offer).unwrap_err().contains("expired"));
    set_clock_behind(Duration::ZERO);
    // After a restart, offline or with the same files from the host.
    assert_eq!(client.cached().bytes(), fixture());
    client.refuses(&files, "expired");
    assert_eq!(client.cached().bytes(), fixture());
}

/// As after sleep, when the running time has stopped on some systems.
#[test]
fn an_authorization_ends_by_the_computers_clock() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let files = authority.publish(&edition(1, &fixture())).unwrap();
    let fresh = client.refresh(&files).unwrap();
    let offer = fresh.snapshot().catalog().search("sky", &host()).remove(0);
    let authorization = fresh.authorize(&offer).unwrap();
    set_clock_ahead(2 * DAY);
    assert!(authorization.check().unwrap_err().contains("expired"));
}

/// Extensions can be close to the JSON nesting limit in their own file.
#[test]
fn deeply_nested_documents_survive_a_restart_and_signer_replacement() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    authority.extension = Some(deep_extension());
    let files = authority.publish(&edition(2, &fixture())).unwrap();
    let fresh = client.refresh(&files).unwrap();
    let cached = client.cached();
    let offer = cached.catalog().search("sky", &host()).remove(0);
    let authorization = fresh.authorize(&offer).unwrap();
    client.refresh(&files).unwrap();
    authorization.check().unwrap();

    authority.extension = None;
    authority.publisher = TestKey::new().unwrap();
    authority.issue_root().unwrap();
    let replacement = authority.publish(&edition(1, &empty())).unwrap();
    client.refresh(&replacement).unwrap();
    assert_eq!(client.cached().generation(), 1);
    assert!(authorization.check().is_err());
}

#[test]
fn a_root_missing_the_publishers_key_can_be_corrected() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = authority.publish(&edition(2, &fixture())).unwrap();
    client.refresh(&first).unwrap();

    authority.omit_publisher_key = true;
    authority.issue_root().unwrap();
    let broken = authority.publish(&edition(3, &empty())).unwrap();
    assert!(client.refresh(&broken).is_err());
    assert_eq!(client.cached().generation(), 2);

    authority.omit_publisher_key = false;
    authority.issue_root().unwrap();
    let corrected = authority.publish(&edition(1, &empty())).unwrap();
    client.refresh(&corrected).unwrap();
    assert_eq!(client.cached().generation(), 1);
}

#[test]
fn replacing_either_online_signer_allows_versions_to_restart() {
    for role in ["timestamp", "snapshot"] {
        let mut authority = Authority::new().unwrap();
        let client = Client::new(&authority);
        let first = authority.publish(&edition(2, &fixture())).unwrap();
        client.refresh(&first).unwrap();

        let key = TestKey::new().unwrap();
        if role == "timestamp" {
            authority.timestamp = Some(key);
        } else {
            authority.snapshot = Some(key);
        }
        authority.issue_root().unwrap();
        let replacement = authority.publish(&edition(1, &empty())).unwrap();
        client.refresh(&replacement).unwrap();
        assert_eq!(client.cached().generation(), 1);
    }
}

#[test]
fn replacing_only_the_targets_key_keeps_the_known_versions() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = authority.publish(&edition(2, &fixture())).unwrap();
    client.refresh(&first).unwrap();

    authority.targets = TestKey::new().unwrap();
    authority.issue_root().unwrap();
    let older = authority.publish(&edition(1, &empty())).unwrap();
    Client::new(&authority).refresh(&older).unwrap();
    client.refuses(&older, "version");
    assert_eq!(client.cached().generation(), 2);
    let newer = authority.publish(&edition(3, &empty())).unwrap();
    client.refresh(&newer).unwrap();
}

/// The owner replaces a lost or stolen signer. The thief had used up the
/// generation numbers; the new signer starts again at 1.
#[test]
fn a_replaced_signer_is_followed_and_the_old_one_refused() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let thief = authority.clone();
    let files = thief.publish(&edition(u64::MAX - 1, &empty())).unwrap();
    client.refresh(&files).unwrap();

    authority.publisher = TestKey::new().unwrap();
    authority.issue_root().unwrap();
    let files = authority.publish(&edition(1, &fixture())).unwrap();
    client.refresh(&files).unwrap();
    assert_eq!(client.cached().generation(), 1);
    assert_eq!(client.cached().bytes(), fixture());

    // The thief hides the new root, but the client remembers it.
    let files = thief.publish(&edition(u64::MAX, &empty())).unwrap();
    client.refuses(&files, "ignature");
    // And the new signer is held to its own generations.
    let second = authority.publish(&edition(2, &empty())).unwrap();
    client.refresh(&second).unwrap();
    let files = authority.publish(&edition(1, &fixture())).unwrap();
    client.refuses(&files, "version");
    assert_eq!(client.cached().generation(), 2);

    // A new client starts at the pinned root and follows as well.
    let new = Client::new(&authority);
    new.refresh(&second).unwrap();
    // With a second replacement, now of every key.
    authority.root = TestKey::new().unwrap();
    authority.targets = TestKey::new().unwrap();
    authority.publisher = TestKey::new().unwrap();
    authority.issue_root().unwrap();
    // Its generation 2 is not the one before.
    let files = authority.publish(&edition(2, &fixture())).unwrap();
    for client in [client, new] {
        client.refresh(&files).unwrap();
        assert_eq!(client.cached().bytes(), fixture());
    }
}

/// A host can keep the rest of the refresh from finishing. The new root
/// counts all the same, or the old signer could go on.
#[test]
fn a_replaced_signer_is_remembered_when_the_refresh_fails() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = authority.publish(&edition(1, &fixture())).unwrap();
    client.refresh(&first).unwrap();
    let old = authority.clone();

    authority.publisher = TestKey::new().unwrap();
    authority.issue_root().unwrap();
    let second = authority.publish(&edition(2, &empty())).unwrap();
    let mut partial = second.clone();
    partial.remove("trust/timestamp.json");
    client.refuses(&partial, "timestamp.json: not found");

    let stolen = old.publish(&edition(3, &empty())).unwrap();
    client.refuses(&stolen, "ignature");
    assert_eq!(client.cached().bytes(), fixture());
    client.refresh(&second).unwrap();
    assert_eq!(client.cached().generation(), 2);
}

#[test]
fn verified_versions_survive_a_failed_refresh() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = edition(1, &fixture());
    let original = authority.publish(&first).unwrap();
    let fresh = client.refresh(&original).unwrap();
    let offer = fresh.snapshot().catalog().search("sky", &host()).remove(0);
    let authorization = fresh.authorize(&offer).unwrap();

    // The timestamp arrived, but not the snapshot.
    let second = authority.publish(&edition(2, &empty())).unwrap();
    let mut partial = second.clone();
    partial.remove("trust/2.snapshot.json");
    client.refuses(&partial, "snapshot.json: not found");
    assert!(authorization.check().unwrap_err().contains("newer catalog"));
    client.refuses(&original, "version");

    // Now the snapshot arrived too. Even a newer timestamp cannot bring
    // back the generation it replaced.
    let mut partial = second.clone();
    partial.retain(|path, _| path.starts_with("trust/"));
    client.refuses(&partial, "catalog.json: not found");
    let mut renewed = first;
    renewed.revision = 3;
    client.refuses(&authority.publish(&renewed).unwrap(), "version");
    assert_eq!(client.cached().generation(), 1);
}

/// Another window of Deckly may have loaded the newer catalog.
#[test]
fn a_newer_catalog_ends_older_authorizations() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = authority.publish(&edition(1, &fixture())).unwrap();
    let fresh = client.refresh(&first).unwrap();
    let offer = fresh.snapshot().catalog().search("sky", &host()).remove(0);
    let authorization = fresh.authorize(&offer).unwrap();
    // Checking again without news changes nothing.
    client.refresh(&first).unwrap();
    authorization.check().unwrap();

    let second = authority.publish(&edition(2, &empty())).unwrap();
    client.refresh(&second).unwrap();
    let error = authorization.check().unwrap_err();
    assert!(error.contains("newer catalog"), "{error}");
    let error = fresh.authorize(&offer).unwrap_err();
    assert!(error.contains("newer catalog"), "{error}");
}

/// Also when the newer catalog itself did not arrive: what is known to be
/// replaced is not current.
#[test]
fn a_replaced_signer_ends_older_authorizations() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = authority.publish(&edition(1, &fixture())).unwrap();
    let fresh = client.refresh(&first).unwrap();
    let offer = fresh.snapshot().catalog().search("sky", &host()).remove(0);
    let authorization = fresh.authorize(&offer).unwrap();

    authority.publisher = TestKey::new().unwrap();
    authority.issue_root().unwrap();
    let mut partial = authority.publish(&edition(1, &fixture())).unwrap();
    partial.remove("trust/timestamp.json");
    client.refuses(&partial, "not found");
    assert!(authorization.check().is_err());
    assert!(fresh.authorize(&offer).is_err());
}

#[test]
fn an_expired_authorization_does_not_come_back() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let files = authority.publish(&edition(1, &fixture())).unwrap();
    let fresh = client.refresh(&files).unwrap();
    let offer = fresh.snapshot().catalog().search("sky", &host()).remove(0);
    let authorization = fresh.authorize(&offer).unwrap();
    let other = authorization.clone();

    set_clock_ahead(2 * DAY);
    assert!(authorization.check().unwrap_err().contains("expired"));
    set_clock_ahead(Duration::ZERO);
    assert!(authorization.check().unwrap_err().contains("expired"));
    assert!(other.check().unwrap_err().contains("expired"));
    assert!(fresh.authorize(&offer).unwrap_err().contains("expired"));
}
