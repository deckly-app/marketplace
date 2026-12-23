//! What a client remembers: through restarts, refused input and failures.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_trust::testing::Authority;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

#[test]
fn the_accepted_snapshot_can_be_browsed_offline_after_a_restart() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    assert!(client.store().cached().unwrap().is_none());

    let catalog = fixture();
    let host = authority.publish(&edition(3, &catalog)).unwrap();
    let accepted = client.refresh(&host).unwrap();

    let cached = client.cached();
    assert_eq!(cached.bytes(), catalog);
    assert_eq!(cached.generation(), 3);
    assert_eq!(cached.issued(), accepted.snapshot().issued());
}

#[test]
fn an_older_generation_is_refused_after_a_restart() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let older = authority.publish(&edition(1, &empty())).unwrap();
    let newer = authority.publish(&edition(2, &fixture())).unwrap();

    client.refresh(&older).unwrap();
    client.refresh(&newer).unwrap();
    client.refuses(&older, "version");
    assert_eq!(client.cached().generation(), 2);
    assert_eq!(client.cached().bytes(), fixture());
    // The refusal changed nothing: the current snapshot still works.
    client.refresh(&newer).unwrap();
}

/// A client that has accepted generation 1.
fn started() -> (Authority, Client) {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let host = authority.publish(&edition(1, &fixture())).unwrap();
    client.refresh(&host).unwrap();
    (authority, client)
}

fn state_file(client: &Client) -> PathBuf {
    client.dir.path().join("marketplace/accepted.json")
}

/// The host is asked for named files with a size limit, and an answer beyond
/// the limit is refused before anything reads it.
#[test]
fn answers_beyond_the_limit_are_refused() {
    let (authority, client) = started();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    for victim in host.keys().filter(|p| !p.contains("root")) {
        let error = client
            .store()
            .refresh(|path, max| {
                let trust = path.starts_with("trust/");
                assert_eq!(max, if trust { 64 * 1024 } else { 16 * 1024 * 1024 });
                if path == victim {
                    return Ok(Some(vec![b' '; max as usize + 1]));
                }
                Ok(host.get(path).cloned())
            })
            .unwrap_err();
        assert!(error.contains("larger than"), "{victim}: {error}");
    }
    assert_eq!(client.cached().generation(), 1);
}

/// "There is no newer root" has to be the host's answer. A failed request
/// could hide that the signer was replaced.
#[test]
fn a_failed_request_is_not_a_missing_file() {
    let (authority, client) = started();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    for victim in host
        .keys()
        .map(String::as_str)
        .filter(|p| *p != "trust/1.root.json")
        .chain(["trust/2.root.json"])
    {
        let error = client
            .store()
            .refresh(|path, _| {
                if path == victim {
                    return Err("connection reset".into());
                }
                Ok(host.get(path).cloned())
            })
            .unwrap_err();
        assert!(error.contains("connection reset"), "{victim}: {error}");
        assert_eq!(client.cached().generation(), 1);
    }
}

/// Without its memory a client would accept an older snapshot, so damage is
/// an error and never a fresh start.
#[test]
fn a_damaged_state_is_not_forgotten() {
    let (authority, client) = started();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    let file = state_file(&client);
    let good = fs::read(&file).unwrap();
    let text = String::from_utf8(good.clone()).unwrap();
    let mut damaged = vec![
        Vec::new(),
        good[..good.len() / 2].to_vec(),
        text.replace("\"format\":1", "\"format\":2").into_bytes(),
        text.replace("Sample Sky", "Sample Fly").into_bytes(),
        br#"{"format":1,"checked":0,"files":{}}"#.to_vec(),
    ];
    // Without any one of its files.
    let state: Value = serde_json::from_slice(&good).unwrap();
    for path in state["files"].as_object().unwrap().keys() {
        let mut state = state.clone();
        state["files"].as_object_mut().unwrap().remove(path);
        damaged.push(serde_json::to_vec(&state).unwrap());
    }
    assert_eq!(damaged.len(), 10);
    for bytes in damaged {
        fs::write(&file, &bytes).unwrap();
        let error = client.store().cached().unwrap_err();
        assert!(error.contains("the saved catalog"), "{error}");
        client.refuses(&host, "the saved catalog");
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
    fs::write(&file, good).unwrap();
    client.refresh(&host).unwrap();
}

/// What cannot be remembered is not accepted.
#[cfg(unix)]
#[test]
fn a_failed_write_keeps_the_accepted_snapshot() {
    use std::os::unix::fs::PermissionsExt;
    let (authority, client) = started();
    let before = fs::read(state_file(&client)).unwrap();
    let host = authority.publish(&edition(2, &empty())).unwrap();

    let dir = client.dir.path().join("marketplace");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    client.refuses(&host, "cannot be saved");
    assert_eq!(client.cached().generation(), 1);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();

    assert_eq!(fs::read(state_file(&client)).unwrap(), before);
    client.refresh(&host).unwrap();
}

/// The same on every system: something is in the way of the new file.
#[test]
fn an_interrupted_write_is_not_the_accepted_snapshot() {
    let (authority, client) = started();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    let partial = client.dir.path().join("marketplace/accepted.json.partial");
    fs::create_dir(&partial).unwrap();
    client.refuses(&host, "cannot be saved");
    assert_eq!(client.cached().generation(), 1);
    fs::remove_dir(&partial).unwrap();

    // Left behind by a crash.
    fs::write(&partial, b"{\"format\":1,").unwrap();
    assert_eq!(client.cached().generation(), 1);
    client.refresh(&host).unwrap();
    assert_eq!(client.cached().generation(), 2);
    assert!(!partial.exists());
}

/// Two windows of Deckly must not put an older snapshot over a newer one.
#[test]
fn only_one_refresh_runs_at_a_time() {
    let (authority, client) = started();
    let second = authority.publish(&edition(2, &empty())).unwrap();
    let third = authority.publish(&edition(3, &fixture())).unwrap();
    let mut asked = false;
    client
        .store()
        .refresh(|path, _| {
            if !std::mem::replace(&mut asked, true) {
                client.refuses(&second, "another refresh is running");
                // Browsing does not wait for it.
                assert_eq!(client.cached().generation(), 1);
            }
            Ok(third.get(path).cloned())
        })
        .unwrap();
    assert_eq!(client.cached().generation(), 3);
}

/// The catalog's name is its hash, so one that is saved is not loaded again.
#[test]
fn an_unchanged_catalog_is_loaded_once() {
    let (authority, client) = started();
    let mut renewed = edition(1, &fixture());
    renewed.revision = 2;
    let host = authority.publish(&renewed).unwrap();
    let mut loaded = Vec::new();
    client
        .store()
        .refresh(|path, _| {
            loaded.push(path.to_string());
            Ok(host.get(path).cloned())
        })
        .unwrap();
    assert_eq!(
        loaded,
        [
            "trust/2.root.json",
            "trust/timestamp.json",
            "trust/2.snapshot.json",
            "trust/1.targets.json",
            "trust/1.catalog-publisher.json",
        ]
    );
    assert_eq!(client.cached().bytes(), fixture());
}
