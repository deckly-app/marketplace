//! Which release a computer is offered, and local search.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;

const LINUX: &str = "--target x86_64-unknown-linux-gnu";
const WINDOWS: &str = "--target x86_64-pc-windows-msvc";
const ARM_MAC: &str = "--target aarch64-apple-darwin";
const INTEL_MAC: &str = "--target x86_64-apple-darwin";

/// `id version` of each hit, in the order shown.
#[track_caller]
fn search(registry: &Registry, words: &str, host: &str) -> Vec<String> {
    let line = ["search", words, host]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    registry
        .client("out", &line)
        .success()
        .lines()
        .filter(|l| !l.starts_with(' '))
        .map(|l| l.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect()
}

fn generated() -> Registry {
    let registry = Registry::fixture();
    registry.generate("out").success();
    registry
}

#[test]
fn each_computer_gets_the_newest_release_that_works_there() {
    let registry = generated();
    for (words, host, expected) in [
        // 0.0.2 dropped Intel Macs and X11.
        (
            "sky",
            format!("{ARM_MAC} --deckly 0.0.6 --protocol 1"),
            "com.example.sky 0.0.2",
        ),
        (
            "sky",
            format!("{INTEL_MAC} --deckly 0.0.6 --protocol 1"),
            "com.example.sky 0.0.1",
        ),
        (
            "sky",
            format!("{LINUX} --session wayland --deckly 0.0.6 --protocol 1"),
            "com.example.sky 0.0.2",
        ),
        (
            "sky",
            format!("{LINUX} --session x11 --deckly 0.0.6 --protocol 1"),
            "com.example.sky 0.0.1",
        ),
        // 0.0.2 needs Deckly 0.0.6, 0.0.1 needs 0.0.4.
        (
            "sky",
            format!("{WINDOWS} --deckly 0.0.5 --protocol 1"),
            "com.example.sky 0.0.1",
        ),
        // 0.0.10 is newer than 0.0.9, but needs protocol 2.
        (
            "dice",
            format!("{WINDOWS} --deckly 0.0.6 --protocol 2"),
            "com.example.dice 0.0.10",
        ),
        (
            "dice",
            format!("{WINDOWS} --deckly 0.0.6 --protocol 1"),
            "com.example.dice 0.0.9",
        ),
    ] {
        assert_eq!(search(&registry, words, &host), [expected], "{host}");
    }
}

#[test]
fn a_computer_without_a_working_release_gets_no_offer() {
    let registry = generated();
    for (words, host) in [
        ("sky", format!("{WINDOWS} --deckly 0.0.3 --protocol 1")),
        ("sky", format!("{WINDOWS} --deckly 0.0.6 --protocol 0")),
        (
            "sky",
            "--target aarch64-pc-windows-msvc --deckly 0.0.6 --protocol 1".into(),
        ),
        // A Linux computer that does not say which session it runs.
        ("sky", format!("{LINUX} --deckly 0.0.6 --protocol 1")),
        // The clock works below Deckly 0.0.9 only.
        ("clock", format!("{WINDOWS} --deckly 0.0.9 --protocol 1")),
    ] {
        assert!(search(&registry, words, &host).is_empty(), "{words} {host}");
    }
    assert_eq!(
        search(
            &registry,
            "clock",
            &format!("{WINDOWS} --deckly 0.0.8 --protocol 1")
        ),
        ["com.deckly.sample-clock 0.0.1"]
    );
}

/// Deckly starts a musl build where it is itself a gnu build, but an exact
/// target decides first, even when its sessions do not fit.
#[test]
fn a_target_for_the_same_processor_and_system_is_a_fallback() {
    let registry = Registry::fixture();
    registry.generate("out").success();
    let arm = "--target aarch64-unknown-linux-gnu --session x11 --deckly 0.0.6 --protocol 1";
    assert_eq!(
        search(&registry, "clock", arm),
        ["com.deckly.sample-clock 0.0.1"]
    );

    let registry = Registry::fixture();
    edit(&registry.release(SKY, "0.0.2"), |r| {
        r["packages"][0]["targets"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"target": "x86_64-unknown-linux-musl", "sessions": ["x11"]}));
    });
    registry.generate("out").success();
    let x11 = format!("{LINUX} --session x11 --deckly 0.0.6 --protocol 1");
    assert_eq!(search(&registry, "sky", &x11), ["com.example.sky 0.0.1"]);
}

#[test]
fn the_offered_package_is_the_one_for_the_computer() {
    let registry = generated();
    let base = "https://github.com/deckly-fixtures/sample-dice/releases/download/v0.0.9/com.example.dice-0.0.9";
    for (host, file) in [
        (format!("{LINUX} --session x11"), "-linux.decklyPlugin"),
        (ARM_MAC.to_string(), "-desktop.decklyPlugin"),
    ] {
        let found = registry
            .client(
                "out",
                &format!("search dice {host} --deckly 0.0.6 --protocol 1"),
            )
            .success();
        assert!(found.contains(&format!("{base}{file}")), "{found}");
    }
}

#[test]
fn search_matches_every_word_in_the_offered_release() {
    let registry = generated();
    let new = format!("{LINUX} --session wayland --deckly 0.0.6 --protocol 2");
    let old = format!("{LINUX} --session x11 --deckly 0.0.6 --protocol 2");
    let sky = ["com.example.sky 0.0.2"];

    assert_eq!(search(&registry, "SKY labs", &new), sky); // name, publisher
    assert_eq!(search(&registry, "forecast", &new), sky); // tag
    assert_eq!(search(&registry, "com.example.sky", &new), sky); // ID
    assert_eq!(search(&registry, "radar", &new), sky); // action
    assert!(search(&registry, "sky dice", &new).is_empty());
    // The release for X11 has no radar yet.
    assert!(search(&registry, "radar", &old).is_empty());
}

#[test]
fn results_have_one_order_with_name_matches_first() {
    let registry = Registry::fixture();
    edit(&registry.release(CLOCK, "0.0.1"), |r| {
        r["tags"][0] = "dice".into()
    });
    registry.generate("out").success();
    let host = format!("{LINUX} --session wayland --deckly 0.0.6 --protocol 2");
    assert_eq!(
        search(&registry, "", &host),
        [
            "com.deckly.sample-clock 0.0.1",
            "com.example.dice 0.0.10",
            "com.example.sky 0.0.2"
        ]
    );
    assert_eq!(
        search(&registry, "dice", &host),
        ["com.example.dice 0.0.10", "com.deckly.sample-clock 0.0.1"]
    );
}
