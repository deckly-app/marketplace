//! Rehearses `docs/signer-recovery.md` with disposable keys: the working
//! signer is lost or stolen, and the offline root puts another in its place.
//! Every call opens the client's folder anew, as after a restart. Days pass
//! on the client's clock only.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_catalog::{Host, Offer};
use deckly_trust::Snapshot;
use deckly_trust::testing::{Authority, Edition, Files, TestKey};
use std::time::SystemTime;

/// What the signer publishes on a day, current for one day.
fn on_day(day: u32, generation: u64, catalog: &[u8]) -> Edition {
    let mut edition = edition(generation, catalog);
    edition.issued += day * DAY;
    edition.expires += day * DAY;
    edition
}

/// The offline step: a new working key, and a root that trusts only that.
fn replace_signer(authority: &mut Authority) {
    authority.publisher = TestKey::new().unwrap();
    authority.issue_root().unwrap();
}

/// The files of `signed` on a host that has the roots of `current`.
fn with_roots_of(signed: &Files, current: &Files) -> Files {
    let mut host = signed.clone();
    for (path, bytes) in current.iter().filter(|(p, _)| p.ends_with(".root.json")) {
        host.insert(path.clone(), bytes.clone());
    }
    host
}

fn sky(snapshot: &Snapshot) -> Offer<'_> {
    let host = Host {
        target: "x86_64-pc-windows-msvc".into(),
        session: None,
        deckly: "0.0.6".parse().unwrap(),
        protocol: 1,
    };
    snapshot.catalog().search("sky", &host).remove(0)
}

/// The fixture with another package hash, as an intruder would sign it.
fn tampered() -> Vec<u8> {
    let text = String::from_utf8(fixture()).unwrap();
    let changed = text.replace("e2579a10", "00000000");
    assert_ne!(changed, text);
    changed.into_bytes()
}

/// The signer's key is lost, so nobody renews the dates.
#[test]
fn an_expired_signer_is_replaced_by_the_offline_root() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let stale = authority.publish(&on_day(0, 1, &fixture())).unwrap();
    let before = client.refresh(&stale).unwrap();
    let saved = client.cached();
    let offer = sky(&saved);
    let old_authorization = before.authorize(&offer).unwrap();

    // Installs stop, browsing goes on.
    set_clock_ahead(2 * DAY);
    client.refuses(&stale, "expired");
    assert!(old_authorization.check().is_err());
    assert_eq!(client.cached().bytes(), fixture());

    let old = authority.clone();
    replace_signer(&mut authority);
    let recovered = authority.publish(&on_day(2, 2, &fixture())).unwrap();
    let fresh = client.refresh(&recovered).unwrap();
    let authorization = fresh.authorize(&offer).unwrap();
    assert!(old_authorization.check().is_err());

    // The old key turns up again and signs with current dates and higher
    // versions. A cache serves the old files. Neither works, whether or not
    // the host shows the new root.
    let newer = old.publish(&on_day(2, 3, &empty())).unwrap();
    for refused in [&newer, &stale] {
        client.refuses(refused, "ignature");
        client.refuses(&with_roots_of(refused, &recovered), "ignature");
    }
    // The refusals changed nothing.
    authorization.check().unwrap();
    assert_eq!(client.cached().generation(), 2);
    client.refresh(&recovered).unwrap();

    // The new signer expires like the one before.
    set_clock_ahead(4 * DAY);
    client.refuses(&recovered, "expired");
}

/// The signer's key is stolen, and clients have accepted what the thief
/// signed. The new root ends that, also while the thief controls the host.
#[test]
fn a_stolen_signer_is_replaced_by_the_offline_root() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let good = authority.publish(&on_day(0, 1, &fixture())).unwrap();
    client.refresh(&good).unwrap();
    let thief = authority.clone();
    let bad = thief.publish(&on_day(0, 5, &tampered())).unwrap();
    let deceived = client.refresh(&bad).unwrap();
    let bad_offer = sky(deceived.snapshot());
    let bad_authorization = deceived.authorize(&bad_offer).unwrap();

    replace_signer(&mut authority);
    let sixth = authority.publish(&on_day(0, 6, &fixture())).unwrap();
    let fresh = client.refresh(&sixth).unwrap();
    assert!(bad_authorization.check().is_err());
    assert!(deceived.authorize(&bad_offer).is_err());
    assert!(fresh.authorize(&bad_offer).is_err());
    fresh.authorize(&sky(fresh.snapshot())).unwrap();

    let seventh = authority.publish(&on_day(0, 7, &empty())).unwrap();
    client.refresh(&seventh).unwrap();
    // The new signer's own files cannot be rolled back.
    client.refuses(&sixth, "version");

    // The thief signs higher versions with later dates, next to the new root.
    let mut later = on_day(20, u64::MAX, &tampered());
    later.issued = SystemTime::now();
    let newer = with_roots_of(&thief.publish(&later).unwrap(), &seventh);
    client.refuses(&newer, "ignature");
    // A client that never ran before is not deceived either.
    let new = Client::new(&authority);
    new.refuses(&newer, "ignature");
    assert!(new.store().cached().unwrap().is_none());

    // The thief makes the next root, signed with the only key there is.
    let mut forger = Authority::new().unwrap();
    forger.root = thief.publisher.clone();
    forger.publisher = thief.publisher.clone();
    forger.issue_root().unwrap();
    forger.issue_root().unwrap();
    let forged = forger.publish(&later).unwrap();
    let mut host = with_roots_of(&forged, &seventh);
    host.insert(
        "trust/3.root.json".into(),
        forged["trust/3.root.json"].clone(),
    );
    client.refuses(&host, "trust/3.root.json: Signature threshold");

    assert_eq!(client.cached().generation(), 7);
    client.refresh(&seventh).unwrap();
    // The owner's next root still follows.
    replace_signer(&mut authority);
    let eighth = authority.publish(&on_day(0, 8, &fixture())).unwrap();
    for client in [client, new] {
        client.refresh(&eighth).unwrap();
        assert_eq!(client.cached().bytes(), fixture());
    }
}

/// A computer was off for over a year. The signer was replaced twice, then
/// all keys, and the roots in between have expired.
#[test]
fn a_client_that_missed_roots_follows_all_of_them() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = authority.publish(&on_day(0, 1, &fixture())).unwrap();
    client.refresh(&first).unwrap();

    let mut replaced = vec![authority.clone()];
    replace_signer(&mut authority);
    replaced.push(authority.clone());
    replace_signer(&mut authority);
    replaced.push(authority.clone());
    let now = SystemTime::now();
    authority.set_offline_expiry(now + 800 * DAY).unwrap();
    authority.root = TestKey::new().unwrap();
    authority.targets = TestKey::new().unwrap();
    replace_signer(&mut authority);
    let current = authority.publish(&on_day(400, 2, &empty())).unwrap();
    set_clock_ahead(400 * DAY);

    // Without one of the roots there is no way to the new signer.
    let mut gap = current.clone();
    gap.remove("trust/2.root.json");
    client.refuses(&gap, "ignature");
    // The connection fails after the first of them. It is remembered.
    let error = client
        .store()
        .refresh(|path| match path {
            "trust/3.root.json" => Err("connection reset".into()),
            _ => Ok(serve(&current, path)),
        })
        .unwrap_err();
    assert!(error.contains("connection reset"), "{error}");
    client.refuses(&first, "ignature");
    assert_eq!(client.cached().bytes(), fixture());

    let mut roots = Vec::new();
    client
        .store()
        .refresh(|path| {
            if path.ends_with(".root.json") {
                roots.push(path.to_string());
            }
            Ok(serve(&current, path))
        })
        .unwrap();
    assert_eq!(roots, [3, 4, 5].map(|n| format!("trust/{n}.root.json")));
    assert_eq!(client.cached().bytes(), empty());

    // None of the three signers on the way counts any more.
    for old in &replaced {
        let newer = old.publish(&on_day(400, 9, &fixture())).unwrap();
        client.refuses(&newer, "ignature");
        client.refuses(&with_roots_of(&newer, &current), "ignature");
    }
    assert_eq!(client.cached().generation(), 2);

    let new = Client::new(&authority);
    new.refresh(&current).unwrap();
}

/// The limit of a replacement: a thief who also controls the host can hide
/// the new root, and goes on until the offline documents expire.
#[test]
fn a_hidden_replacement_counts_once_the_offline_documents_expire() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let thief = authority.clone();
    let now = SystemTime::now();
    authority.set_offline_expiry(now + 800 * DAY).unwrap();
    replace_signer(&mut authority);

    set_clock_ahead(364 * DAY);
    let hidden = thief.publish(&on_day(364, 5, &tampered())).unwrap();
    client.refresh(&hidden).unwrap();

    // A year after the first root. The thief's own dates are still current.
    set_clock_ahead(366 * DAY);
    let hidden = thief.publish(&on_day(366, 6, &tampered())).unwrap();
    client.refuses(&hidden, "expired");
    Client::new(&authority).refuses(&hidden, "expired");

    // The client reaches the owner's files again.
    let recovered = authority.publish(&on_day(366, 1, &fixture())).unwrap();
    client.refresh(&recovered).unwrap();
    assert_eq!(client.cached().bytes(), fixture());
    client.refuses(&hidden, "ignature");
}
