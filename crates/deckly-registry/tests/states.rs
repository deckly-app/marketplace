//! What maintainers record about a plugin after its approval.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod submitted;

use common::*;
use deckly_catalog::{Catalog, Revocations};
use deckly_registry::Authorization::IndependentReview;
use deckly_registry::submission::Check;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use submitted::*;

fn file(registry: &Registry, n: usize) -> PathBuf {
    registry.plugin(SKY).join(format!("states/{n}.json"))
}

/// Record `n` about Sample Sky, with `more` fields or other values.
fn decide(registry: &Registry, n: usize, state: &str, change: &str, more: Value) {
    let mut record = json!({
        "id": SKY, "state": state, "change": change, "account": 11,
        "at": format!("2026-02-0{n}T10:00:00Z"), "reason": format!("Made-up reason {n}.")
    });
    let fields = record.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    fs::create_dir_all(registry.plugin(SKY).join("states")).unwrap();
    fs::write(file(registry, n), record.to_string()).unwrap();
}

fn package(registry: &Registry, version: &str) -> Value {
    let record = fs::read(registry.release(SKY, version)).unwrap();
    let record: Value = serde_json::from_slice(&record).unwrap();
    record["packages"][0]["sha256"].clone()
}

fn revoke(registry: &Registry, n: usize, version: &str) {
    let packages = [package(registry, version)];
    let more = json!({"version": version, "packages": packages});
    decide(registry, n, "revoked", "set", more);
}

fn catalog(registry: &Registry, out: &str) -> Catalog {
    Catalog::parse(&fs::read(registry.out(out).join("catalog.json")).unwrap()).unwrap()
}

fn revocations(registry: &Registry, out: &str) -> Revocations {
    let bytes = fs::read(registry.out(out).join("revocations.json")).unwrap();
    Revocations::parse(&bytes).unwrap()
}

/// Where the catalog has Sample Sky: listed, unlisted, suspended, and
/// whether it is deprecated.
fn places(catalog: &Catalog) -> [bool; 4] {
    let withheld = |list: &[deckly_catalog::Withheld]| list.iter().any(|w| w.listing.id == SKY);
    [
        catalog.listings.iter().any(|l| l.id == SKY),
        withheld(&catalog.unlisted),
        withheld(&catalog.suspended),
        catalog.all().any(|l| l.id == SKY && l.deprecated.is_some()),
    ]
}

#[test]
fn the_states_of_a_listing_are_apart_and_can_be_lifted() {
    let registry = Registry::fixture();
    registry.generate("0").success();
    let untouched = tree(&registry.out("0"));
    let steps = [
        ("unlisted", "set", [false, true, false, false]),
        ("deprecated", "set", [false, true, false, true]),
        // A suspension is shown, also of a plugin that is not listed.
        ("suspended", "set", [false, false, true, true]),
        ("unlisted", "lift", [false, false, true, true]),
        ("suspended", "lift", [true, false, false, true]),
        ("deprecated", "lift", [true, false, false, false]),
        ("suspended", "set", [false, false, true, false]),
        ("suspended", "lift", [true, false, false, false]),
    ];
    for (n, (state, change, expected)) in (1..).zip(steps) {
        decide(&registry, n, state, change, json!({}));
        let out = n.to_string();
        registry
            .generate_after(&(n - 1).to_string(), &out)
            .success();
        assert_eq!(places(&catalog(&registry, &out)), expected, "record {n}");
        assert_eq!(revocations(&registry, &out), Revocations::default());
        // The details and images stay for those who have a copy.
        assert_eq!(tree(&registry.out(&out)).len(), untouched.len());
    }
    // The history stays, and nothing of it is in the catalog.
    assert_eq!(tree(&registry.plugin(SKY).join("states")).len(), 8);
    assert_eq!(tree(&registry.out("8")), untouched);
}

#[test]
fn a_revocation_is_for_one_exact_release_and_beats_its_approval() {
    let registry = Registry::fixture();
    registry.generate("before").success();
    revoke(&registry, 1, "0.0.2");
    // It is still approved, with its approval record.
    assert!(approval(&registry.release(SKY, "0.0.2")).exists());
    let text = registry.validate().success();
    assert_eq!(text, "valid: 3 plugins, 4 approved releases\n");
    registry.generate_after("before", "out").success();

    let listed = catalog(&registry, "out");
    let sky = listed.listings.iter().find(|l| l.id == SKY).unwrap();
    let versions: Vec<_> = sky.releases.iter().map(|r| r.version.to_string()).collect();
    assert_eq!(versions, ["0.0.1"]);
    let revoked = revocations(&registry, "out");
    assert_eq!(revoked.revocations.len(), 1);
    let blocked = |version| {
        let package = package(&registry, version);
        revoked.of(package.as_str().unwrap()).is_some()
    };
    assert!(blocked("0.0.2") && !blocked("0.0.1"));

    // Approving it once more, or withdrawing it, changes nothing.
    approve_by_hand(&registry.release(SKY, "0.0.2"));
    registry.generate_after("out", "again").success();
    assert_eq!(tree(&registry.out("out")), tree(&registry.out("again")));
    edit(&registry.release(SKY, "0.0.2"), |r| {
        r["review"] = "rejected".into()
    });
    registry.generate_after("out", "withdrawn").success();
    assert_eq!(tree(&registry.out("out")), tree(&registry.out("withdrawn")));

    // With the last one revoked too, the plugin is gone, the list is not.
    revoke(&registry, 2, "0.0.1");
    registry.generate_after("out", "all").success();
    assert_eq!(places(&catalog(&registry, "all")), [false; 4]);
    assert_eq!(revocations(&registry, "all").revocations.len(), 2);
}

#[test]
fn a_revoked_package_does_not_come_back_as_another_version() {
    let registry = Registry::fixture();
    revoke(&registry, 1, "0.0.2");
    let hash = package(&registry, "0.0.2");
    edit(&registry.release(SKY, "0.0.3"), |r| {
        r["packages"][0]["sha256"] = hash
    });
    registry.validate().refused("0.0.3.json");
}

#[test]
fn state_records_are_strict() {
    let refused = |state: &str, change: &str, more: Value, problem: &str| {
        let registry = Registry::fixture();
        decide(&registry, 1, state, change, more);
        registry.validate().refused(problem);
        registry.validate().refused("states");
        registry.generate("out").refused(problem);
        assert!(!registry.out("out").exists());
    };
    let suspend = |more, problem| refused("suspended", "set", more, problem);
    suspend(json!({"surprise": 1}), "unknown field `surprise`");
    suspend(json!({"id": DICE}), "for another plugin");
    suspend(json!({"account": 0}), "the account is 0");
    suspend(json!({"account": "someone"}), "invalid type");
    for at in [
        "2026-02-30T10:00:00Z",
        "2026-02-01",
        "2026-02-01T10:00:00.5Z",
        "2026-02-01T10:00:00+01:00",
    ] {
        suspend(json!({"at": at}), "is not a time like");
    }
    for reason in [String::new(), " ".into(), "a\nb".into(), "x".repeat(501)] {
        suspend(json!({"reason": reason}), "the reason is not one line");
    }
    suspend(json!({"replacement": DICE}), "only a deprecation");
    suspend(json!({"version": "0.0.2"}), "nothing else, names a version");
    refused("paused", "set", json!({}), "unknown variant `paused`");
    refused("suspended", "lift", json!({}), "lifts what is not set");

    let deprecate =
        |other, problem| refused("deprecated", "set", json!({"replacement": other}), problem);
    deprecate(SKY, "not another plugin");
    deprecate("../x", "not another plugin");
    deprecate("com.example.unknown", "com.example.unknown has no record");

    let sky = Registry::fixture();
    let (first, second) = (package(&sky, "0.0.1"), package(&sky, "0.0.2"));
    let revoke = |more, problem| refused("revoked", "set", more, problem);
    // Never a whole plugin.
    revoke(json!({}), "names a version and its packages");
    revoke(
        json!({"version": "0.0.2"}),
        "names a version and its packages",
    );
    revoke(
        json!({"version": "0.0.2", "packages": [first]}),
        "not the ones that `states` revokes",
    );
    revoke(
        json!({"version": "0.0.2", "packages": [first, second]}),
        "not the ones that `states` revokes",
    );
    revoke(
        json!({"version": "0.0.9", "packages": [second]}),
        "there is no record of it",
    );
    revoke(
        json!({"version": "0.0.3", "packages": [package(&sky, "0.0.3")]}),
        "never approved",
    );
    let more = json!({"version": "0.0.2", "packages": [second]});
    refused("revoked", "lift", more, "a revocation is permanent");
}

#[test]
fn state_records_are_one_history() {
    let sequence = |second: &dyn Fn(&Registry), problem: &str| {
        let registry = Registry::fixture();
        decide(&registry, 1, "suspended", "set", json!({}));
        second(&registry);
        registry.validate().refused(problem);
    };
    sequence(
        &|r| decide(r, 2, "suspended", "set", json!({})),
        "already set",
    );
    sequence(
        &|r| decide(r, 3, "suspended", "lift", json!({})),
        "not numbered 1 to 2",
    );
    sequence(
        &|r| {
            decide(
                r,
                2,
                "suspended",
                "lift",
                json!({"at": "2026-02-01T10:00:00Z"}),
            )
        },
        "not later than the record before",
    );
    sequence(
        &|r| fs::write(r.plugin(SKY).join("states/notes.txt"), "x").unwrap(),
        "not numbered",
    );
    let twice = Registry::fixture();
    revoke(&twice, 1, "0.0.2");
    revoke(&twice, 2, "0.0.2");
    twice.validate().refused("already set");
}

#[cfg(unix)]
#[test]
fn a_linked_folder_of_states_is_refused() {
    let registry = Registry::fixture();
    decide(&registry, 1, "suspended", "set", json!({}));
    let states = registry.plugin(SKY).join("states");
    fs::rename(&states, registry.out("elsewhere")).unwrap();
    for target in ["elsewhere", "missing"] {
        std::os::unix::fs::symlink(registry.out(target), &states).unwrap();
        registry.validate().refused("is not a folder");
        fs::remove_file(&states).unwrap();
    }
}

/// What the published catalog shows can only be lifted, not edited away.
#[test]
fn a_published_state_keeps_its_record() {
    for state in ["unlisted", "deprecated", "suspended", "revoked"] {
        let published = || {
            let registry = Registry::fixture();
            if state == "revoked" {
                revoke(&registry, 1, "0.0.2");
            } else {
                decide(&registry, 1, state, "set", json!({}));
            }
            registry.generate("first").success();
            registry
        };
        let problem = format!("is published as {state}, but");

        let registry = published();
        fs::remove_dir_all(registry.plugin(SKY).join("states")).unwrap();
        registry.generate("alone").success();
        registry.generate_after("first", "next").refused(&problem);
        assert!(!registry.out("next").exists());

        for (field, value) in [
            ("reason", "Something else."),
            ("at", "2026-01-31T10:00:00Z"),
        ] {
            let registry = published();
            edit_only(&file(&registry, 1), |r| r[field] = value.into());
            registry.generate_after("first", "next").refused(&problem);
        }
    }
    let registry = Registry::fixture();
    decide(
        &registry,
        1,
        "deprecated",
        "set",
        json!({"replacement": DICE}),
    );
    registry.generate("first").success();
    edit_only(&file(&registry, 1), |r| r["replacement"] = CLOCK.into());
    registry
        .generate_after("first", "next")
        .refused("is published as deprecated, but");

    // The published catalog without its revocations is no help.
    fs::remove_file(registry.out("first/revocations.json")).unwrap();
    registry
        .generate_after("first", "next")
        .refused("revocations.json");
}

#[test]
fn a_suspended_plugin_takes_no_release_until_that_is_lifted() {
    let s = Submission::good().open();
    let request = s.request(IndependentReview);
    for registry in [&s.registry, &s.submitted] {
        decide(registry, 1, "suspended", "set", json!({}));
    }
    s.blocked(Check::Record, "suspended since 2026-02-01T10:00:00Z");
    s.blocked(
        Check::Record,
        "until a maintainer lifts that: Made-up reason 1.",
    );
    s.refused(&request, "suspended since");
    for registry in [&s.registry, &s.submitted] {
        decide(registry, 2, "suspended", "lift", json!({}));
    }
    assert_eq!(s.check().blockers.count, 0);
    s.approve(&request).unwrap();

    // The other states do not stop a publisher from repairing the plugin.
    for registry in [&s.registry, &s.submitted] {
        decide(registry, 3, "unlisted", "set", json!({}));
        decide(registry, 4, "deprecated", "set", json!({}));
        revoke(registry, 5, "0.0.2");
    }
    assert_eq!(s.check().blockers.count, 0);
}

/// Neither its own state, nor that of another plugin.
#[test]
fn a_submission_never_touches_a_state() {
    let refused = |change: &dyn Fn(&Submission), problem: &str| {
        let s = Submission::good();
        for registry in [&s.registry, &s.submitted] {
            decide(registry, 1, "suspended", "set", json!({}));
        }
        change(&s);
        s.blocked(Check::Record, problem);
        s.blocked(Check::Record, "suspended").candidate
    };
    let only = "only maintainers record the state";
    refused(
        &|s| decide(&s.submitted, 2, "suspended", "lift", json!({})),
        only,
    );
    refused(
        &|s| edit_only(&file(&s.submitted, 1), |r| r["reason"] = "Fine.".into()),
        only,
    );
    refused(
        &|s| fs::remove_dir_all(s.submitted.plugin(SKY).join("states")).unwrap(),
        "states/1.json: removed",
    );
    refused(
        &|s| {
            let folder = s.submitted.plugin(DICE).join("states");
            fs::create_dir_all(&folder).unwrap();
            let mut record = fs::read_to_string(file(&s.submitted, 1)).unwrap();
            record = record.replace(SKY, DICE);
            fs::write(folder.join("1.json"), record).unwrap();
        },
        "com.example.dice/states/1.json: does not belong",
    );
}

/// The reviewer sees what is new since the last release that was good.
#[test]
fn a_release_is_not_compared_with_a_revoked_one() {
    let s = Submission::good();
    let text = |s: &Submission| s.check().markdown();
    assert!(text(&s).contains("since 0.0.2"));
    for registry in [&s.registry, &s.submitted] {
        revoke(registry, 1, "0.0.2");
    }
    assert!(text(&s).contains("since 0.0.1") && !text(&s).contains("since 0.0.2"));
}

#[test]
fn clients_refuse_malformed_states_and_revocations() {
    let registry = Registry::fixture();
    decide(&registry, 1, "suspended", "set", json!({}));
    registry.generate("out").success();
    let good: Value =
        serde_json::from_slice(&fs::read(registry.out("out/catalog.json")).unwrap()).unwrap();
    let refused = |change: &dyn Fn(&mut Value), problem: &str| {
        let mut value = good.clone();
        change(&mut value);
        let error = Catalog::parse(value.to_string().as_bytes()).unwrap_err();
        assert!(error.contains(problem), "{error}");
    };
    refused(
        &|c| c["suspended"][0]["reason"] = "".into(),
        "the reason is empty",
    );
    refused(&|c| c["suspended"][0]["since"] = "today".into(), "since");
    // In two places at once, and a rule for listings anywhere.
    refused(&|c| c["unlisted"] = c["suspended"].clone(), SKY);
    refused(
        &|c| c["suspended"][0]["listing"]["repository"] = "http://x".into(),
        "repository",
    );

    let entry = |id: &str, version: &str, package: &str| {
        json!({"id": id, "version": version, "packages": [package], "reason": "Made up.",
               "since": "2026-02-01T10:00:00Z"})
    };
    let parse = |list: Vec<Value>| {
        let text = json!({"format": 1, "revocations": list}).to_string();
        Revocations::parse(text.as_bytes())
    };
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    assert!(parse(vec![entry(SKY, "0.0.1", &a), entry(SKY, "0.0.2", &b)]).is_ok());
    for (list, problem) in [
        (vec![entry("../x", "0.0.1", &a)], "plugin ID"),
        (vec![entry(SKY, "0.0.1-beta", &a)], "stable version"),
        (vec![entry(SKY, "0.0.1", "abc")], "SHA-256"),
        (
            vec![entry(SKY, "0.0.1", &a), entry(SKY, "0.0.2", &a)],
            "repeats a package",
        ),
        (vec![Value::Null; 10_001], "invalid type"),
        (
            vec![entry(SKY, "0.0.1", &a); 10_001],
            "more than 10000 revocations",
        ),
    ] {
        let error = parse(list).unwrap_err();
        assert!(error.contains(problem), "{error}");
    }
}
