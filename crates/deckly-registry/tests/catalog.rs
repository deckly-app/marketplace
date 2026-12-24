//! From registry records to an offered release, through the real programs.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use std::fs;
use std::path::Path;

const WAYLAND: &str =
    "--target x86_64-unknown-linux-gnu --session wayland --deckly 0.0.6 --protocol 1";

#[test]
fn a_generated_catalog_offers_a_searched_plugin() {
    let registry = Registry::fixture();
    registry.generate("out").success();
    let found = registry
        .client("out", &format!("search sky {WAYLAND}"))
        .success();
    assert_eq!(
        found,
        "com.example.sky 0.0.2 Sample Sky\n  \
         https://github.com/deckly-fixtures/sample-sky/releases/download/v0.0.2/com.example.sky-0.0.2.decklyPlugin\n"
    );
}

#[test]
fn identical_approved_inputs_give_identical_files() {
    let registry = Registry::fixture();
    registry.generate("first").success();

    // The same facts, written differently: compact JSON, sorted keys, and
    // lists without a meaningful order reversed.
    for (id, version) in [(SKY, "0.0.1"), (SKY, "0.0.2"), (DICE, "0.0.9")] {
        edit(&registry.release(id, version), |r| {
            for list in ["tags", "packages"] {
                r[list].as_array_mut().unwrap().reverse();
            }
            for package in r["packages"].as_array_mut().unwrap() {
                package["targets"].as_array_mut().unwrap().reverse();
            }
        });
    }
    // Candidates outside the approved set leave no trace.
    fs::remove_file(registry.release(SKY, "0.0.3")).unwrap();
    registry.generate("second").success();

    let first = tree(&registry.out("first"));
    assert_eq!(first, tree(&registry.out("second")));
    // The index, the revocations, five approved releases, three icons and
    // one screenshot.
    assert_eq!(first.len(), 2 + 5 + 4);
    let index = String::from_utf8(first["catalog.json"].clone()).unwrap();
    assert!(index.starts_with(r#"{"format":1,"listings":["#));
    // The digest recorded for the screenshot's bytes in the fixture.
    assert!(first.contains_key(
        "media/a32f58b2ff6399fa6317e865335545776d8e34823f1b608c83436ee413ec0f19.png"
    ));
}

/// The approvals in the fixtures are made up. With UPDATE_FIXTURES=1 this
/// writes them for the records as they are.
#[test]
fn the_fixtures_have_approvals_for_their_approved_releases() {
    let plugins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/registry/plugins");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        for file in tree(&plugins).keys().filter(|f| f.contains("/releases/")) {
            approve_by_hand(&plugins.join(file));
        }
    }
    Registry::fixture().validate().success();
}
