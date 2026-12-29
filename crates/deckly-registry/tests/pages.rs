//! The web pages of the plugins, next to a published catalog.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(generated: &Path, site: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_deckly-registry"))
        .args([OsStr::new("pages"), generated.as_os_str(), site.as_os_str()])
        .output()
        .unwrap()
}

/// Generates the registry into `name` and writes its pages to the site.
fn pages(registry: &Registry, name: &str) -> PathBuf {
    registry.generate(name).success();
    let site = registry.out("site");
    fs::create_dir_all(&site).unwrap();
    let out = run(&registry.out(name), &site);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    site
}

fn page(site: &Path, id: &str) -> String {
    fs::read_to_string(site.join("plugins").join(id).join("index.html")).unwrap()
}

fn read(site: &Path, path: &str) -> String {
    fs::read_to_string(site.join(path)).unwrap()
}

fn ids(registry: &Registry) -> Vec<String> {
    let folders = fs::read_dir(registry.root().join("plugins")).unwrap();
    let ids: Vec<_> = folders
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    ids
}

/// Every address in the attributes `name` of `html`.
fn addresses<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    let start = format!(" {name}=\"");
    let parts = html.split(start.as_str()).skip(1);
    parts.map(|p| p.split('"').next().unwrap()).collect()
}

fn pause(registry: &Registry, state: &str) {
    let states = registry.plugin(SKY).join("states");
    fs::create_dir_all(&states).unwrap();
    let record = serde_json::json!({
        "id": SKY, "state": state, "change": "set", "account": 11,
        "at": "2026-02-01T10:00:00Z", "reason": "Checked <b>again</b>.",
    });
    fs::write(states.join("1.json"), record.to_string()).unwrap();
}

#[test]
fn every_listed_plugin_has_a_page_and_one_that_opens_deckly() {
    let registry = Registry::fixture();
    let site = pages(&registry, "generated");
    for id in ids(&registry) {
        let html = page(&site, &id);
        for text in [
            &format!("href=\"deckly://install/{id}\""),
            ">Open in Deckly</a>",
            ">Get Deckly</a>",
            "Needs Deckly 0.0.",
            "Declared access",
            "/buttons/install-in-deckly.svg)]",
            &format!("/marketplace/install/{id}/)"),
        ] {
            assert!(html.contains(text), "{id}: no {text}");
        }
        // Who came to read is not sent to Deckly.
        assert!(!html.contains("http-equiv=\"refresh\""));

        // One click in the README is enough for who has Deckly.
        let install = read(&site, &format!("install/{id}/index.html"));
        assert!(install.contains(&format!("content=\"0; url=deckly://install/{id}\"")));
        assert!(install.contains(">Get Deckly</a>"));
        assert!(install.contains(&format!("href=\"../../plugins/{id}/\"")));
    }
}

#[test]
fn every_link_and_picture_of_the_site_is_there() {
    let registry = Registry::fixture();
    let site = pages(&registry, "generated");
    let mut checked = 0;
    for file in tree(&site).keys() {
        let file = site.join(file);
        if file.extension() != Some(OsStr::new("html")) {
            continue;
        }
        let html = fs::read_to_string(&file).unwrap();
        // Nothing runs but the site's own two scripts, and nothing is loaded from
        // another site.
        assert_eq!(html.matches("<script").count(), 2);
        assert!(!html.contains("javascript:") && !html.contains(" style="));
        let sources = addresses(&html, "src");
        for source in &sources {
            assert!(!source.contains(':'), "{source}");
        }
        for address in sources.into_iter().chain(addresses(&html, "href")) {
            if address.contains(':') {
                assert!(address.starts_with("https://") || address.starts_with("deckly://"));
                continue;
            }
            let path = address.split(['?', '#']).next().unwrap();
            let mut target = file.parent().unwrap().join(path);
            if path.ends_with('/') {
                target.push("index.html");
            }
            // The catalog's pictures are published before the pages.
            let below = target.components().skip_while(|c| c.as_os_str() != "media");
            let media = registry.out("generated").join(below.collect::<PathBuf>());
            assert!(target.is_file() || media.is_file(), "{file:?}: {address}");
            checked += 1;
        }
    }
    assert!(checked > 40, "{checked}");
}

#[test]
fn the_home_page_and_the_categories_have_cards() {
    let registry = Registry::fixture();
    edit(&registry.release(DICE, "0.0.10"), |r| {
        r["categories"] = serde_json::json!(["Table Games"]);
    });
    let site = pages(&registry, "generated");
    let home = read(&site, "index.html");
    for id in ids(&registry) {
        assert!(home.contains(&format!("href=\"plugins/{id}/\"")), "{id}");
    }
    assert!(home.contains(">3 plugins</p>"));
    assert!(home.contains("href=\"categories/table-games/\""));
    let games = read(&site, "categories/table-games/index.html");
    assert!(games.contains("<h1 id=\"title\">Table Games</h1>"));
    assert!(games.contains(">1 plugin</p>"));
    assert!(games.contains(&format!("href=\"../../plugins/{DICE}/\"")));
    assert!(!games.contains(&format!("href=\"../../plugins/{SKY}/\"")));
}

#[test]
fn pages_follow_the_catalog_and_leave_the_rest_alone() {
    let registry = Registry::fixture();
    let site = pages(&registry, "first");
    fs::create_dir(site.join("trust")).unwrap();
    fs::write(site.join("trust/timestamp.json"), "{}").unwrap();
    fs::remove_dir_all(registry.plugin("com.example.dice")).unwrap();
    pages(&registry, "second");
    assert!(!site.join("plugins/com.example.dice").exists());
    assert!(page(&site, SKY).contains("Open in Deckly"));
    assert_eq!(
        fs::read_to_string(site.join("trust/timestamp.json")).unwrap(),
        "{}"
    );
}

#[test]
fn a_withheld_plugin_says_why() {
    for (state, card) in [("suspended", true), ("unlisted", false)] {
        let registry = Registry::fixture();
        pause(&registry, state);
        let site = pages(&registry, "generated");
        let html = page(&site, SKY);
        assert!(
            html.contains("Checked &lt;b&gt;again&lt;/b&gt;."),
            "{state}"
        );
        assert!(!html.contains("deckly://install/"), "{state}");
        assert!(html.contains("Get Deckly"));
        // The button in the README leads to the reason, not to Deckly.
        let install = read(&site, &format!("install/{SKY}/index.html"));
        assert!(!install.contains("deckly://install/"), "{state}");
        assert!(install.contains(&format!("content=\"0; url=../../plugins/{SKY}/\"")));
        let home = read(&site, "index.html");
        assert_eq!(home.contains(&format!("plugins/{SKY}/")), card, "{state}");
        assert_eq!(home.contains("Paused by the maintainers"), card, "{state}");
    }
}

#[test]
fn a_page_names_the_first_deckly_that_is_too_new() {
    let registry = Registry::fixture();
    edit(&registry.release(SKY, "0.0.2"), |r| {
        r["deckly"] = serde_json::json!({"min": "0.0.9", "below": "0.2.0"});
    });
    let html = page(&pages(&registry, "generated"), SKY);
    assert!(html.contains("Needs Deckly 0.0.9 or newer, but not 0.2.0 or anything newer."));
}

#[test]
fn a_card_has_a_small_picture() {
    let registry = Registry::fixture();
    let site = pages(&registry, "generated");
    let home = read(&site, "index.html");
    let small: Vec<_> = addresses(&home, "src")
        .into_iter()
        .filter(|s| s.ends_with(".jpg"))
        .collect();
    assert!(!small.is_empty());
    for path in small {
        assert!(
            fs::read(site.join(path))
                .unwrap()
                .starts_with(b"\xff\xd8\xff")
        );
    }
}

#[test]
fn a_catalog_that_cannot_be_read_changes_nothing() {
    let registry = Registry::fixture();
    let site = pages(&registry, "generated");
    let before = tree(&site);
    let broken = registry.out("broken");
    registry.generate("broken").success();
    fs::remove_dir_all(broken.join("details")).unwrap();
    assert!(!run(&broken, &site).status.success());
    assert_eq!(tree(&site), before);
}

#[cfg(unix)]
#[test]
fn a_linked_folder_is_not_written_through() {
    let registry = Registry::fixture();
    registry.generate("generated").success();
    let (site, elsewhere) = (registry.out("site"), registry.out("elsewhere"));
    fs::create_dir(&site).unwrap();
    fs::create_dir(&elsewhere).unwrap();
    fs::write(elsewhere.join("kept"), "").unwrap();
    std::os::unix::fs::symlink(&elsewhere, site.join("plugins")).unwrap();
    assert!(!run(&registry.out("generated"), &site).status.success());
    assert!(elsewhere.join("kept").exists());
}
