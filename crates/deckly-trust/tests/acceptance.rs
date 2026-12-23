//! Which snapshots a client accepts.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_trust::testing::Authority;

#[test]
fn a_current_signed_snapshot_is_accepted_byte_for_byte() {
    let authority = Authority::new().unwrap();
    let catalog = fixture();
    let host = authority.publish(&edition(7, &catalog)).unwrap();

    let fresh = Client::new(&authority).refresh(&host).unwrap();
    let snapshot = fresh.snapshot();
    assert_eq!(snapshot.bytes(), catalog);
    assert_eq!(snapshot.generation(), 7);
    let ids: Vec<_> = snapshot.catalog().listings.iter().map(|l| &l.id).collect();
    assert_eq!(
        ids,
        [
            "com.deckly.sample-clock",
            "com.example.dice",
            "com.example.sky"
        ]
    );
}

/// A client that has accepted generation 1.
fn started() -> (Authority, Client) {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let host = authority.publish(&edition(1, &fixture())).unwrap();
    client.refresh(&host).unwrap();
    (authority, client)
}

#[test]
fn missing_and_altered_files_are_refused() {
    let (authority, client) = started();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    let loaded: Vec<_> = host.keys().filter(|p| !p.contains("root")).collect();
    assert_eq!(loaded.len(), 5, "{loaded:?}");
    for path in loaded {
        let mut missing = host.clone();
        missing.remove(path);
        client.refuses(&missing, "not found");

        // One other digit or letter, so the size and the JSON stay valid.
        let mut altered = host.clone();
        let bytes = altered.get_mut(path).unwrap();
        let at = bytes.iter().rposition(u8::is_ascii_alphanumeric).unwrap();
        bytes[at] = if bytes[at] == b'1' { b'2' } else { b'1' };
        assert!(client.refresh(&altered).is_err(), "altered {path}");

        assert_eq!(client.cached().generation(), 1);
        assert_eq!(client.cached().bytes(), fixture());
    }
    client.refresh(&host).unwrap();
}

/// Every file is authentic, but they do not belong together.
#[test]
fn files_of_two_generations_do_not_mix() {
    let (authority, client) = started();
    let second = authority.publish(&edition(2, &empty())).unwrap();
    let third = authority.publish(&edition(3, &fixture())).unwrap();
    for name in ["snapshot.json", "catalog-publisher.json"] {
        let mut host = third.clone();
        let old = second[&format!("trust/2.{name}")].clone();
        host.insert(format!("trust/3.{name}"), old);
        assert!(client.refresh(&host).is_err(), "mixed {name}");
        assert_eq!(client.cached().generation(), 1);
    }
}

#[test]
fn a_generation_never_gets_another_catalog() {
    let (authority, client) = started();
    let mut replaced = edition(1, &empty());
    replaced.revision = 2;
    let host = authority.publish(&replaced).unwrap();
    client.refuses(&host, "generation 1 was replaced");
    assert_eq!(client.cached().bytes(), fixture());
}

#[test]
fn a_renewal_keeps_the_generation() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let mut same = edition(1, &fixture());
    client.refresh(&authority.publish(&same).unwrap()).unwrap();
    same.revision = 2;
    same.expires += DAY;
    let fresh = client.refresh(&authority.publish(&same).unwrap()).unwrap();
    assert_eq!(fresh.snapshot().generation(), 1);
}

/// The publisher's key is online. It signs catalogs and nothing else.
#[test]
fn the_publisher_cannot_extend_its_own_authority() {
    let (authority, client) = started();

    let mut forged = authority.clone();
    forged.targets = authority.publisher.clone();
    let host = forged.publish(&edition(2, &empty())).unwrap();
    client.refuses(&host, "ignature");

    let mut other = Authority::new().unwrap();
    other.issue_root().unwrap();
    let foreign = other.publish(&edition(2, &empty())).unwrap();
    let mut host = authority.publish(&edition(2, &empty())).unwrap();
    let root = "trust/2.root.json".to_string();
    host.insert(root.clone(), foreign[&root].clone());
    client.refuses(&host, "ignature");
    assert_eq!(client.cached().generation(), 1);
}

#[test]
fn a_key_without_a_delegation_is_refused() {
    let (authority, client) = started();
    let mut forged = authority.clone();
    forged.publisher = deckly_trust::testing::TestKey::new().unwrap();
    let host = forged.publish(&edition(2, &empty())).unwrap();
    client.refuses(&host, "ignature");
}

/// Also when the offline key delegated too much by mistake.
#[test]
fn a_delegation_is_for_the_catalog_only() {
    let (authority, client) = started();
    for paths in [&["*"][..], &["catalog.json", "revocations.json"], &[]] {
        let mut wide = authority.clone();
        wide.paths = paths.iter().map(|p| p.to_string()).collect();
        let host = wide.publish(&edition(2, &empty())).unwrap();
        assert!(client.refresh(&host).is_err(), "accepted {paths:?}");
        assert_eq!(client.cached().generation(), 1);
    }
}

#[test]
fn a_catalog_from_another_role_is_refused() {
    let (mut authority, client) = started();
    authority.targets_list_catalog = true;
    let host = authority.publish(&edition(2, &empty())).unwrap();
    client.refuses(&host, "also signed by another role");
}

#[test]
fn a_signature_does_not_make_an_invalid_catalog_valid() {
    let (authority, client) = started();
    for (catalog, problem) in [
        (&br#"{"format":2,"listings":[]}"#[..], "format 2"),
        (b"\xff", "not valid"),
    ] {
        let host = authority.publish(&edition(2, catalog)).unwrap();
        client.refuses(&host, problem);
        assert_eq!(client.cached().generation(), 1);
    }
}

#[test]
fn stale_dates_are_refused() {
    let (authority, client) = started();
    let mut stale = edition(2, &empty());
    stale.issued -= 2 * DAY;
    stale.expires = stale.issued + DAY;
    let host = authority.publish(&stale).unwrap();
    client.refuses(&host, "expired");
    // Not for a new client either.
    Client::new(&authority).refuses(&host, "expired");
    assert_eq!(client.cached().generation(), 1);
}

/// A stolen publisher key must not be able to keep clients on one catalog
/// for years.
#[test]
fn a_snapshot_cannot_claim_to_stay_current_for_long() {
    let (authority, client) = started();
    let mut long = edition(2, &empty());
    long.expires = long.issued + 31 * DAY;
    client.refuses(
        &authority.publish(&long).unwrap(),
        "more than 30 days ahead",
    );
    long.expires = long.issued + 29 * DAY;
    client.refresh(&authority.publish(&long).unwrap()).unwrap();
}

/// With a clock that is behind, stale snapshots would look current.
#[test]
fn a_wrong_clock_is_noticed() {
    let (authority, client) = started();
    let mut future = edition(2, &empty());
    future.issued += HOUR;
    let host = authority.publish(&future).unwrap();
    client.refuses(&host, "clock");

    let host = authority.publish(&edition(2, &empty())).unwrap();
    set_clock_ahead(HOUR);
    client.refresh(&host).unwrap();
    set_clock_ahead(HOUR / 2);
    client.refuses(&host, "clock");
    // Browsing goes on.
    assert_eq!(client.cached().generation(), 2);
    set_clock_ahead(2 * HOUR);
    client.refresh(&host).unwrap();
}
