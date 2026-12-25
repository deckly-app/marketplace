//! Test and production trust never mix.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_trust::testing::Authority;
use deckly_trust::{Store, TrustRoot};

/// Until the owner provisions one, production accepts nothing at all, also
/// in a build that has the test signer. From then on it is the first root of
/// this repository: `docs/owner-setup.md` adds both in one change.
#[test]
fn production_pins_the_first_root_of_this_repository_or_nothing() {
    let first = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../trust/1.root.json");
    if first.exists() {
        let first = std::fs::read(first).unwrap();
        assert_eq!(TrustRoot::production().unwrap().bytes(), first);
    } else {
        let error = TrustRoot::production().unwrap_err();
        assert!(error.contains("no production root"), "{error}");
    }
}

#[test]
fn a_test_client_refuses_other_roots() {
    for environment in ["production", ""] {
        let authority = Authority::for_environment(environment).unwrap();
        let error = TrustRoot::test(authority.first_root()).unwrap_err();
        assert!(error.contains("not a test root"), "{error}");
    }
    for bytes in [&b""[..], b"{}", b"\xff"] {
        assert!(TrustRoot::test(bytes).is_err());
    }
    // Altered after signing.
    let root = String::from_utf8(Authority::new().unwrap().first_root().to_vec()).unwrap();
    let altered = root.replace("\"threshold\": 1", "\"threshold\": 2");
    assert_ne!(root, altered);
    assert!(TrustRoot::test(altered.as_bytes()).is_err());
    // Its hosts could replace a file while a client reads the others.
    let old = "\"consistent_snapshot\": true";
    let altered = root.replace(old, "\"consistent_snapshot\": false");
    let error = TrustRoot::test(altered.as_bytes()).unwrap_err();
    assert!(error.contains("consistent snapshots"), "{error}");
}

#[test]
fn a_root_cannot_move_to_another_environment() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let host = authority.publish(&edition(1, &fixture())).unwrap();
    client.refresh(&host).unwrap();

    authority.environment = "production".into();
    authority.issue_root().unwrap();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    client.refuses(&host, "not a test root");
    assert_eq!(client.cached().generation(), 1);
}

#[test]
fn another_authority_is_refused_and_so_is_its_saved_catalog() {
    let ours = Authority::new().unwrap();
    let theirs = Authority::new().unwrap();
    let client = Client::new(&ours);
    let host = ours.publish(&edition(1, &fixture())).unwrap();
    let foreign = theirs.publish(&edition(9, &empty())).unwrap();
    client.refuses(&foreign, "signature");
    client.refresh(&host).unwrap();
    client.refuses(&foreign, "signature");
    assert_eq!(client.cached().generation(), 1);

    // The same folder opened with another root: neither browsed nor replaced.
    let mixed = Store::new(
        client.dir.path().join("marketplace"),
        TrustRoot::test(theirs.first_root()).unwrap(),
    );
    let error = mixed.cached().unwrap_err();
    assert!(error.contains("the saved catalog is not valid"), "{error}");
    let before = client.cached();
    let error = mixed.refresh(|path| Ok(serve(&foreign, path))).unwrap_err();
    assert!(
        error.contains("the record of trusted versions is not valid"),
        "{error}"
    );
    assert_eq!(client.cached().bytes(), before.bytes());
}

/// Not even for one version on the way to a root that fits again.
#[test]
fn every_root_on_the_way_is_for_the_same_environment() {
    let mut authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let host = authority.publish(&edition(1, &fixture())).unwrap();
    client.refresh(&host).unwrap();

    authority.environment = "production".into();
    authority.issue_root().unwrap();
    authority.environment = "test".into();
    authority.issue_root().unwrap();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    client.refuses(&host, "not a test root");
    Client::new(&authority).refuses(&host, "not a test root");
    assert_eq!(client.cached().generation(), 1);
}
