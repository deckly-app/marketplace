//! What a client loads, and what it refuses to use.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use deckly_catalog::{Catalog, Client, Host};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;

const HOST: &str = "--target x86_64-pc-windows-msvc --deckly 0.0.6 --protocol 1";

fn host() -> Host {
    Host {
        target: "x86_64-pc-windows-msvc".into(),
        session: None,
        deckly: "0.0.6".parse().unwrap(),
        protocol: 1,
    }
}

fn index() -> Value {
    let registry = Registry::fixture();
    registry.generate("out").success();
    serde_json::from_slice(&fs::read(registry.out("out").join("catalog.json")).unwrap()).unwrap()
}

fn parse(value: &Value) -> Result<Catalog, String> {
    Catalog::parse(&serde_json::to_vec(value).unwrap())
}

#[test]
fn browsing_loads_one_index_and_reveals_nothing() {
    let registry = Registry::fixture();
    registry.generate("out").success();
    let requests = RefCell::new(Vec::new());
    let mut client = Client::new(|path: &str, _max: u64| {
        requests.borrow_mut().push(path.to_string());
        fs::read(registry.out("out").join(path)).map_err(|e| e.to_string())
    });

    let catalog = client.catalog().unwrap();
    for query in ["sky", "dice", "secret words", ""] {
        catalog.search(query, &host());
    }
    assert_eq!(*requests.borrow(), ["catalog.json"]);

    // Opening one listing loads its files, named after their content.
    let found = catalog.search("sky", &host());
    let details = client.details(&found[0]).unwrap();
    assert_eq!(
        details.changelog,
        "Adds Storm Radar. Drops X11 and Intel Macs."
    );
    let screenshot = client.image(&details.screenshots[0]).unwrap();
    assert!(screenshot.starts_with(b"\x89PNG"));
    let requests = requests.borrow();
    assert_eq!(requests.len(), 3);
    assert!(requests[1].starts_with("details/"));
    assert_eq!(
        requests[2],
        "media/a32f58b2ff6399fa6317e865335545776d8e34823f1b608c83436ee413ec0f19.png"
    );
}

#[test]
fn show_prints_the_offered_release() {
    let registry = Registry::fixture();
    registry.generate("out").success();
    let text = registry
        .client("out", &format!("show {SKY} {HOST}"))
        .success();
    for part in [
        "Sample Sky 0.0.2",
        "Example Sky Labs (community)",
        "https://github.com/deckly-fixtures/sample-sky at 8c531ed469edbd05268156533b3ccefb8e11ef89",
        "1300000 bytes, SHA-256 e2579a10ced8a6c6b4798d670b9f655f4cf9f591f5c50e15481a11ffa2ec1fef",
        "Adds Storm Radar.",
        "Network: sky.example.com: Loads the made-up conditions.",
        "2 images verified",
    ] {
        assert!(text.contains(part), "no {part:?} in: {text}");
    }
    registry
        .client(
            "out",
            "show com.example.sky --target aarch64-pc-windows-msvc --deckly 0.0.6 --protocol 1",
        )
        .refused("no release of com.example.sky works on this computer");
    registry
        .client("out", &format!("show com.example.gone {HOST}"))
        .refused("com.example.gone is not in the catalog");
}

#[test]
fn replaced_and_missing_files_are_refused() {
    for dir in ["details", "media"] {
        let registry = Registry::fixture();
        registry.generate("out").success();
        let files: Vec<_> = fs::read_dir(registry.out("out").join(dir))
            .unwrap()
            .map(|f| f.unwrap().path())
            .collect();
        for file in &files {
            // The same size, so only the hash can tell.
            let mut bytes = fs::read(file).unwrap();
            *bytes.last_mut().unwrap() ^= 1;
            fs::write(file, bytes).unwrap();
        }
        let show = format!("show {SKY} {HOST}");
        registry
            .client("out", &show)
            .refused("is not the approved file");
        for file in &files {
            fs::write(file, vec![b' '; 4 * 1024 * 1024]).unwrap();
        }
        registry
            .client("out", &show)
            .refused("is not the approved file");
        for file in &files {
            fs::remove_file(file).unwrap();
        }
        registry.client("out", &show).refused(&format!("{dir}/"));
        // The index still works.
        registry
            .client("out", &format!("search sky {HOST}"))
            .success();
    }
}

#[test]
fn details_of_another_release_are_refused() {
    let registry = Registry::fixture();
    registry.generate("out").success();
    edit(&registry.out("out").join("catalog.json"), |c| {
        c["listings"][2]["releases"][0]["details"] =
            c["listings"][2]["releases"][1]["details"].clone();
    });
    registry
        .client("out", &format!("show {SKY} {HOST}"))
        .refused("belongs to com.example.sky 0.0.1");
}

/// A newer registry can add information without breaking this client, but
/// not change what a release needs: that takes a new format number.
#[test]
fn unknown_fields_are_ignored_and_other_formats_refused() {
    let mut value = index();
    value["later"] = json!({"a": 1});
    value["listings"][2]["releases"][0]["later"] = json!([]);
    assert_eq!(parse(&value).unwrap().search("sky", &host()).len(), 1);

    let error = Catalog::parse(br#"{"format":2,"plugins":{}}"#).unwrap_err();
    assert!(error.contains("format 2 is not supported"), "{error}");
}

/// The order in the file decides nothing.
#[test]
fn the_newest_release_is_found_in_any_order() {
    let mut value = index();
    value["listings"].as_array_mut().unwrap().reverse();
    for listing in value["listings"].as_array_mut().unwrap() {
        listing["releases"].as_array_mut().unwrap().reverse();
    }
    let catalog = parse(&value).unwrap();
    let found = catalog.search("sky", &host());
    assert_eq!(found[0].release.version.to_string(), "0.0.2");
}

#[test]
fn oversized_versions_are_not_echoed_in_catalog_errors() {
    let mut value = index();
    value["listings"][2]["releases"][0]["version"] = format!("0.0.2+{}", "x".repeat(1024)).into();
    let error = parse(&value).unwrap_err();
    assert!(error.contains("not a stable version") && error.len() < 512);
}

#[test]
fn the_client_stops_decoding_at_the_list_limit() {
    let mut value = index();
    let mut tags = vec![json!("tag"); 10];
    tags.push(Value::Null);
    value["listings"][2]["releases"][0]["tags"] = tags.into();
    let error = parse(&value).unwrap_err();
    assert!(error.contains("more than 10 tags"), "{error}");
}

#[test]
fn over_limit_lists_are_rejected_before_their_contents() {
    let mut catalog = parse(&index()).unwrap();
    let listing = &mut catalog.listings[2];
    let release = &mut listing.releases[0];
    release.tags = vec![String::new(); 11];
    assert_eq!(release.problems(&listing.id), ["more than 10 tags"]);
}

#[test]
fn client_requires_stable_deckly_bounds_and_excludes_the_upper_version() {
    let mut value = index();
    let range = |min: &str, below: &str| json!({"min": min, "below": below});
    value["listings"][2]["releases"][0]["deckly"] = range("0.0.4", "0.0.6");
    let catalog = parse(&value).unwrap();
    let found = catalog.search("sky", &host());
    assert_eq!(found[0].release.version.to_string(), "0.0.1");

    for version in ["0.0.6+build", "0.0.6-rc"] {
        for invalid in [range("0.0.4", version), range(version, "0.0.9")] {
            value["listings"][2]["releases"][0]["deckly"] = invalid;
            assert!(parse(&value).is_err(), "{version}");
            // The public selector can also be given a release directly.
            let release: deckly_catalog::Release =
                serde_json::from_value(value["listings"][2]["releases"][0].clone()).unwrap();
            assert!(release.package_for(&host()).is_none(), "{version}");
        }
    }
}

#[test]
fn a_malformed_catalog_is_refused_as_a_whole() {
    fn release(c: &mut Value) -> &mut Value {
        &mut c["listings"][2]["releases"][0]
    }
    #[track_caller]
    fn refuses(change: impl FnOnce(&mut Value), problem: &str) {
        let mut value = index();
        change(&mut value);
        let error = parse(&value).unwrap_err();
        assert!(error.contains(problem), "{error}");
    }
    refuses(
        |c| c["listings"][1] = c["listings"][2].clone(),
        "plugin com.example.sky is listed twice",
    );
    refuses(|c| c["listings"][2]["id"] = "../x".into(), "bad plugin ID");
    refuses(
        |c| c["listings"][2]["releases"][1] = c["listings"][2]["releases"][0].clone(),
        "version 0.0.2 is listed twice",
    );
    refuses(
        |c| release(c)["icon"]["sha256"] = "../../etc/passwd".into(),
        "the icon has no lowercase SHA-256",
    );
    refuses(
        |c| release(c)["packages"][0]["url"] = "file:///x".into(),
        "not an https address",
    );
    refuses(
        |c| release(c)["packages"][0]["bytes"] = json!(-1),
        "invalid value",
    );
    refuses(
        |c| release(c)["version"] = "0.0.2-rc.1".into(),
        "not a stable version",
    );
    refuses(|c| release(c)["packages"] = json!([]), "no packages");
    refuses(
        |c| release(c)["name"] = "\u{1b}[2J".into(),
        "control character",
    );

    let error = Catalog::parse(&vec![b' '; 16 * 1024 * 1024 + 1]).unwrap_err();
    assert!(error.contains("too large"), "{error}");
}
