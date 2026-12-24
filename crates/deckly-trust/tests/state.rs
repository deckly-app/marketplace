//! What a client remembers: through restarts, refused input and failures.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_trust::testing::Authority;
use serde_json::Value;
use std::cell::Cell;
use std::fs;
use std::io::Read;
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

/// The catalog to browse.
fn state_file(client: &Client) -> PathBuf {
    client.dir.path().join("marketplace/accepted.json")
}

/// The keys and versions that newer files have to follow.
fn trust_file(client: &Client) -> PathBuf {
    client.dir.path().join("marketplace/trust.json")
}

/// A host's answer that never ends. It counts what is read of it.
struct Endless<'a>(&'a Cell<u64>);

impl Read for Endless<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        buffer.fill(b' ');
        self.0.set(self.0.get() + buffer.len() as u64);
        Ok(buffer.len())
    }
}

#[test]
fn an_answer_is_read_up_to_its_limit_only() {
    let (authority, client) = started();
    let host = authority.publish(&all_new(2)).unwrap();
    for victim in host
        .keys()
        .map(String::as_str)
        .filter(|p| *p != "trust/1.root.json")
        .chain(["trust/2.root.json"])
    {
        let read = Cell::new(0);
        let error = client
            .store()
            .refresh(|path| {
                Ok(if path == victim {
                    Some(Box::new(Endless(&read)) as Box<dyn Read>)
                } else {
                    serve(&host, path).map(|bytes| Box::new(bytes) as Box<dyn Read>)
                })
            })
            .unwrap_err();
        assert!(error.contains("larger than"), "{victim}: {error}");
        let max = if victim.starts_with("trust/") {
            64 * 1024
        } else if victim.ends_with(".revocations.json") {
            8 * 1024 * 1024
        } else {
            16 * 1024 * 1024
        };
        assert_eq!(read.get(), max + 1, "{victim}");
    }
    assert_eq!(client.cached().generation(), 1);
}

/// "There is no newer root" has to be the host's answer. A failed request
/// could hide that the signer was replaced.
#[test]
fn a_failed_request_is_not_a_missing_file() {
    let (authority, client) = started();
    let host = authority.publish(&all_new(2)).unwrap();
    for victim in host
        .keys()
        .map(String::as_str)
        .filter(|p| *p != "trust/1.root.json")
        .chain(["trust/2.root.json"])
    {
        let error = client
            .store()
            .refresh(|path| {
                if path == victim {
                    return Err("connection reset".into());
                }
                Ok(serve(&host, path))
            })
            .unwrap_err();
        assert!(error.contains("connection reset"), "{victim}: {error}");
        assert_eq!(client.cached().generation(), 1);
    }
}

/// Every way in which this test damages a file, from its good bytes.
fn damages(good: &[u8]) -> Vec<Vec<u8>> {
    let text = String::from_utf8(good.to_vec()).unwrap();
    vec![
        Vec::new(),
        good[..good.len() / 2].to_vec(),
        text.replace("\"format\":1", "\"format\":2").into_bytes(),
        br#"{"format":1,"content":{}}"#.to_vec(),
    ]
}

/// Earlier records embedded the signed objects directly. Even a record
/// too deep to parse as one document must keep its rollback protection.
#[test]
fn an_existing_record_with_embedded_documents_can_be_reopened() {
    let (mut authority, client) = started();
    let older = authority.publish(&edition(1, &fixture())).unwrap();
    authority.extension = Some(deep_extension());
    let current = authority.publish(&edition(2, &empty())).unwrap();
    let document = |name| std::str::from_utf8(&current[name]).unwrap();
    let legacy = format!(
        r#"{{"format":1,"content":{{"checked":0,"roots":[],"timestamp":{},"snapshot":{}}}}}"#,
        document("trust/timestamp.json"),
        document("trust/2.snapshot.json"),
    );
    fs::write(trust_file(&client), legacy).unwrap();

    client.refuses(&older, "version 1 of timestamp");
    client.refresh(&current).unwrap();
    assert_eq!(client.cached().generation(), 2);
    client.refuses(&older, "version 1 of timestamp");
}

/// Without its record a client would accept an older snapshot, so damage is
/// an error and never a fresh start. Browsing does not need the record.
#[test]
fn a_damaged_record_is_not_forgotten() {
    let (mut authority, client) = started();
    authority.issue_root().unwrap();
    let second = authority.publish(&edition(2, &fixture())).unwrap();
    client.refresh(&second).unwrap();
    let third = authority.publish(&edition(3, &empty())).unwrap();
    let file = trust_file(&client);
    let good = fs::read(&file).unwrap();

    let mut damaged = damages(&good);
    let record: Value = serde_json::from_slice(&good).unwrap();
    for name in ["timestamp", "snapshot"] {
        let mut record = record.clone();
        let text = &mut record["content"][name];
        let mut document: Value = serde_json::from_str(text.as_str().unwrap()).unwrap();
        document["signed"]["version"] = 1.into();
        *text = document.to_string().into();
        damaged.push(serde_json::to_vec(&record).unwrap());
    }
    let mut record = record;
    record["content"]["roots"][0] = "{}".into();
    damaged.push(serde_json::to_vec(&record).unwrap());
    for bytes in damaged {
        assert_ne!(bytes, good);
        fs::write(&file, &bytes).unwrap();
        client.refuses(&third, "the record of trusted versions");
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(client.cached().bytes(), fixture());
    }
    fs::write(&file, good).unwrap();
    client.refresh(&third).unwrap();
}

#[test]
fn a_lost_record_is_noticed() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let first = authority.publish(&edition(1, &fixture())).unwrap();
    let fresh = client.refresh(&first).unwrap();
    let second = authority.publish(&edition(2, &empty())).unwrap();
    fs::remove_file(trust_file(&client)).unwrap();
    client.refuses(&second, "the record of trusted versions is missing");
    assert_eq!(client.cached().bytes(), fixture());
    // Nothing says any more that this one is the newest.
    let host = deckly_catalog::Host {
        target: "x86_64-pc-windows-msvc".into(),
        session: None,
        deckly: "0.0.6".parse().unwrap(),
        protocol: 1,
    };
    let offer = fresh.snapshot().catalog().search("sky", &host).remove(0);
    let error = fresh.authorize(&offer).unwrap_err();
    assert!(error.contains("is missing"), "{error}");
}

/// The catalog can be loaded again; what may replace it is still known.
#[test]
fn a_damaged_catalog_is_not_shown_and_gets_replaced() {
    let (authority, client) = started();
    let first = authority.publish(&edition(1, &fixture())).unwrap();
    let second = authority.publish(&edition(2, &fixture())).unwrap();
    client.refresh(&second).unwrap();
    let file = state_file(&client);
    let good = fs::read(&file).unwrap();
    let text = String::from_utf8(good.clone()).unwrap();

    let mut damaged = damages(&good);
    damaged.push(text.replace("Sample Sky", "Sample Fly").into_bytes());
    // Without any one of its files.
    let state: Value = serde_json::from_slice(&good).unwrap();
    let files = state["content"]["files"].as_object().unwrap();
    assert_eq!(files.len(), 7);
    for path in files.keys() {
        let mut state = state.clone();
        let files = state["content"]["files"].as_object_mut().unwrap();
        files.remove(path);
        damaged.push(serde_json::to_vec(&state).unwrap());
    }
    for bytes in damaged {
        assert_ne!(bytes, good);
        fs::write(&file, &bytes).unwrap();
        let error = client.store().cached().unwrap_err();
        assert!(error.contains("the saved catalog"), "{error}");
        client.refuses(&first, "version");
        client.refresh(&second).unwrap();
        assert_eq!(client.cached().bytes(), fixture());
    }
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
    let first = authority.publish(&edition(1, &fixture())).unwrap();
    let partial = client.dir.path().join("marketplace/accepted.json.partial");
    fs::create_dir(&partial).unwrap();
    client.refuses(&host, "cannot be saved");
    assert_eq!(client.cached().generation(), 1);
    // The newer one was seen, so there is no way back to loading this one.
    client.refuses(&first, "version");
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
        .refresh(|path| {
            if !std::mem::replace(&mut asked, true) {
                client.refuses(&second, "another refresh is running");
                // Browsing does not wait for it.
                assert_eq!(client.cached().generation(), 1);
            }
            Ok(serve(&third, path))
        })
        .unwrap();
    assert_eq!(client.cached().generation(), 3);
}

/// The names of the catalog and the revocations are their hashes, so saved
/// ones are not loaded again.
#[test]
fn an_unchanged_catalog_is_loaded_once() {
    let authority = Authority::new().unwrap();
    let client = Client::new(&authority);
    let mut renewed = edition(1, &fixture());
    client
        .refresh(&authority.publish(&renewed).unwrap())
        .unwrap();
    renewed.revision = 2;
    let host = authority.publish(&renewed).unwrap();
    let mut loaded = Vec::new();
    client
        .store()
        .refresh(|path| {
            loaded.push(path.to_string());
            Ok(serve(&host, path))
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
            "trust/1.revocations.json",
        ]
    );
    assert_eq!(client.cached().bytes(), fixture());
}

/// The limit counts from the pinned root, not per refresh. Reaching it does
/// not take away what was accepted.
#[test]
fn many_new_roots_do_not_make_the_state_unreadable() {
    let (mut authority, client) = started();
    for generation in [2, 3] {
        for _ in 0..128 {
            authority.issue_root().unwrap();
        }
        let host = authority.publish(&edition(generation, &empty())).unwrap();
        client.refresh(&host).unwrap();
        assert_eq!(client.cached().generation(), generation);
        client.refresh(&host).unwrap();
        // A new client gets there in one go.
        Client::new(&authority).refresh(&host).unwrap();
    }
    authority.issue_root().unwrap();
    let host = authority.publish(&edition(4, &fixture())).unwrap();
    for _ in 0..2 {
        client.refuses(&host, "256");
        assert_eq!(client.cached().generation(), 3);
    }
}

/// As with a slow download, or a computer that slept through one.
#[test]
fn a_snapshot_that_expires_while_it_loads_is_not_accepted() {
    let (authority, client) = started();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    let error = client
        .store()
        .refresh(|path| {
            if !path.starts_with("trust/") {
                set_clock_ahead(2 * DAY);
            }
            Ok(serve(&host, path))
        })
        .unwrap_err();
    assert!(error.contains("expired"), "{error}");
    assert_eq!(client.cached().bytes(), fixture());
}

/// An error always means that the accepted snapshot is the one before.
#[cfg(unix)]
#[test]
fn a_write_that_may_not_last_does_not_replace_the_snapshot() {
    use std::os::unix::fs::PermissionsExt;
    let (authority, client) = started();
    let host = authority.publish(&edition(2, &empty())).unwrap();
    // Files can be renamed in it, but it cannot be opened to sync them.
    let dir = client.dir.path().join("marketplace");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o300)).unwrap();
    client.refuses(&host, "cannot be saved");
    assert_eq!(client.cached().generation(), 1);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(client.cached().generation(), 1);
    client.refresh(&host).unwrap();
    assert_eq!(client.cached().generation(), 2);
}

#[test]
fn losing_the_saved_catalog_does_not_allow_an_older_one() {
    let (authority, client) = started();
    let first = authority.publish(&edition(1, &fixture())).unwrap();
    let second = authority.publish(&edition(2, &empty())).unwrap();
    client.refresh(&second).unwrap();
    fs::remove_file(state_file(&client)).unwrap();

    client.refuses(&first, "version");
    assert!(client.store().cached().unwrap().is_none());
    client.refresh(&second).unwrap();
    assert_eq!(client.cached().generation(), 2);
}
