//! Following a published catalog with the next one.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use serde_json::{Value, json};
use std::fs;

const HOST: &str = "--target x86_64-pc-windows-msvc --deckly 0.0.6 --protocol 1";

/// Publishes the fixture, changes the registry, and generates again.
fn next(change: impl FnOnce(&Registry)) -> (Registry, Run) {
    let registry = Registry::fixture();
    registry.generate("first").success();
    change(&registry);
    let run = registry.generate_after("first", "second");
    (registry, run)
}

#[track_caller]
fn refuses(change: impl FnOnce(&Registry), problem: &str) {
    let (registry, run) = next(change);
    run.refused(problem);
    assert!(!registry.out("second").exists());
}

#[test]
fn a_new_approval_adds_a_release() {
    let (registry, run) = next(|r| {
        edit(&r.release(CLOCK, "0.0.2"), |c| {
            c["review"] = "approved".into()
        })
    });
    run.success();
    let found = registry
        .client("second", &format!("search clock {HOST}"))
        .success();
    assert!(
        found.starts_with("com.deckly.sample-clock 0.0.2"),
        "{found}"
    );
}

#[test]
fn withdrawing_an_approval_offers_the_release_before() {
    let (registry, run) = next(|r| {
        edit(&r.release(SKY, "0.0.2"), |c| {
            c["review"] = "rejected".into()
        })
    });
    run.success();
    let found = registry
        .client("second", &format!("search sky {HOST}"))
        .success();
    assert!(found.starts_with("com.example.sky 0.0.1"), "{found}");
}

#[test]
fn a_published_release_cannot_change_or_disappear() {
    fn sky(change: impl FnOnce(&mut Value)) -> impl FnOnce(&Registry) {
        move |r| edit(&r.release(SKY, "0.0.1"), change)
    }
    let changed = "com.example.sky 0.0.1 is published with another package, source or protocol";
    refuses(
        sky(|r| r["packages"][0]["sha256"] = "0".repeat(64).into()),
        changed,
    );
    refuses(sky(|r| r["packages"][0]["bytes"] = 1.into()), changed);
    refuses(
        sky(|r| drop(r["packages"][0]["targets"].as_array_mut().unwrap().pop())),
        changed,
    );
    refuses(
        sky(|r| r["source"]["revision"] = "0".repeat(40).into()),
        changed,
    );
    refuses(sky(|r| r["protocol"] = 2.into()), changed);
    // Withdrawing it does not open its version to another package.
    refuses(
        sky(|r| {
            r["review"] = "rejected".into();
            r["packages"][0]["bytes"] = 1.into();
        }),
        changed,
    );
    refuses(
        |r| {
            fs::remove_file(r.release(SKY, "0.0.1")).unwrap();
            fs::remove_file(approval(&r.release(SKY, "0.0.1"))).unwrap();
        },
        "com.example.sky 0.0.1 is published but has no record",
    );
    refuses(
        |r| fs::remove_dir_all(r.plugin(SKY)).unwrap(),
        "com.example.sky is published but has no record",
    );
}

#[test]
fn a_published_plugin_keeps_its_publisher() {
    refuses(
        |r| {
            edit(&r.plugin(SKY).join("plugin.json"), |p| {
                p["publisher"]["id"] = "somebody".into()
            });
            approve_by_hand(&r.release(SKY, "0.0.1"));
            approve_by_hand(&r.release(SKY, "0.0.2"));
        },
        "com.example.sky is published with another publisher",
    );
    // A new display name is no new publisher.
    let (_, run) = next(|r| {
        edit(&r.plugin(SKY).join("plugin.json"), |p| {
            p["publisher"]["name"] = "Sky Labs".into()
        });
    });
    run.success();
}

/// Moving every record to another repository leaves the packages wrong too,
/// so this also names the repository.
#[test]
fn a_published_plugin_keeps_its_repository() {
    refuses(
        |r| {
            let old = "deckly-fixtures/sample-sky";
            let mut files = vec![r.plugin(SKY).join("plugin.json")];
            files.extend(["0.0.1", "0.0.2", "0.0.3"].map(|v| r.release(SKY, v)));
            for file in files {
                let text = fs::read_to_string(&file).unwrap();
                fs::write(&file, text.replace(old, "somebody/sky")).unwrap();
            }
            approve_by_hand(&r.release(SKY, "0.0.1"));
            approve_by_hand(&r.release(SKY, "0.0.2"));
        },
        "com.example.sky is published from another repository",
    );
}

#[test]
fn an_existing_catalog_is_not_overwritten() {
    let registry = Registry::fixture();
    registry.generate("out").success();
    let before = tree(&registry.out("out"));
    edit(&registry.release(SKY, "0.0.2"), |r| {
        r["review"] = "rejected".into()
    });
    registry.generate("out").refused("already exists");
    assert_eq!(before, tree(&registry.out("out")));
    // Nothing is left behind next to it.
    let names: Vec<_> = fs::read_dir(registry.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != "out" && n != "registry")
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn a_thousand_listings_fit_one_index() {
    let registry = Registry::fixture();
    let template: Value =
        serde_json::from_slice(&fs::read(registry.release(DICE, "0.0.9")).unwrap()).unwrap();
    let mut plugin: Value =
        serde_json::from_slice(&fs::read(registry.plugin(DICE).join("plugin.json")).unwrap())
            .unwrap();
    let icon = fs::read(registry.plugin(DICE).join("media/icon.png")).unwrap();
    for i in 0..1000 {
        let id = format!("com.example.many-{i}");
        let dir = registry.plugin(&id);
        fs::create_dir_all(dir.join("releases")).unwrap();
        fs::create_dir_all(dir.join("media")).unwrap();
        fs::write(dir.join("media/icon.png"), &icon).unwrap();
        plugin["id"] = id.clone().into();
        fs::write(dir.join("plugin.json"), plugin.to_string()).unwrap();
        for (n, version) in ["0.0.1", "0.0.2"].into_iter().enumerate() {
            let mut release = template.clone();
            release["id"] = id.clone().into();
            release["version"] = version.into();
            release["name"] = format!("Many {i}").into();
            release["actions"][0]["id"] = format!("{id}.roll").into();
            let mut package = template["packages"][1].clone();
            package["sha256"] = format!("{:064x}", i * 2 + n + 1).into();
            package["url"] = format!(
                "https://github.com/deckly-fixtures/sample-dice/releases/download/v{version}/{id}.decklyPlugin"
            )
            .into();
            release["packages"] = json!([package]);
            fs::write(registry.release(&id, version), release.to_string()).unwrap();
            approve_by_hand(&registry.release(&id, version));
        }
    }
    registry.generate("out").success();
    let found = registry
        .client("out", &format!("search many {HOST}"))
        .success();
    assert_eq!(found.matches(" 0.0.2 Many ").count(), 1000);
}
