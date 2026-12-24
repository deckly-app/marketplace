//! What the registry refuses.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use common::*;
use serde_json::{Value, json};
use std::fs;

/// Validation names the file and the problem, and nothing is generated.
#[track_caller]
fn refuses(registry: &Registry, file: &str, problem: &str) {
    registry.validate().refused(problem);
    registry.validate().refused(file);
    registry.generate("refused").refused(problem);
    assert!(!registry.out("refused").exists());
}

#[track_caller]
fn refuses_release(change: impl FnOnce(&mut Value), problem: &str) {
    let registry = Registry::fixture();
    edit(&registry.release(SKY, "0.0.2"), change);
    refuses(&registry, "com.example.sky/releases/0.0.2.json", problem);
}

#[test]
fn the_fixture_registry_is_valid() {
    let text = Registry::fixture().validate().success();
    assert_eq!(text, "valid: 3 plugins, 5 approved releases\n");
}

#[test]
fn only_approved_releases_enter_the_catalog() {
    for review in ["rejected", "pending", "superseded"] {
        let registry = Registry::fixture();
        edit(&registry.release(SKY, "0.0.2"), |r| {
            r["review"] = review.into();
            r["changelog"] = "never published".into();
        });
        registry.generate("out").success();
        let mut files = tree(&registry.out("out"));
        let index = String::from_utf8(files.remove("catalog.json").unwrap()).unwrap();
        assert!(!index.contains("0.0.2"), "{review}");
        assert!(!index.contains("0.0.3") && !index.contains("Rejected"));
        for bytes in files.into_values() {
            assert!(!String::from_utf8_lossy(&bytes).contains("never published"));
        }
    }
}

#[test]
fn a_plugin_without_an_approved_release_is_not_listed() {
    let registry = Registry::fixture();
    edit(&registry.release(CLOCK, "0.0.1"), |r| {
        r["review"] = "rejected".into()
    });
    registry.generate("out").success();
    let index = fs::read_to_string(registry.out("out").join("catalog.json")).unwrap();
    assert!(!index.contains(CLOCK));
}

#[test]
fn candidates_are_checked_too() {
    let registry = Registry::fixture();
    edit(&registry.release(SKY, "0.0.3"), |r| {
        r["packages"][0]["sha256"] = "abc".into()
    });
    refuses(&registry, "com.example.sky/releases/0.0.3.json", "SHA-256");
}

#[test]
fn malformed_release_records_are_refused() {
    let long = |n: usize| Value::from("x".repeat(n));
    refuses_release(|r| r["sessions"] = json!([]), "unknown field `sessions`");
    refuses_release(|r| r["review"] = "maybe".into(), "unknown variant `maybe`");
    refuses_release(
        |r| drop(r.as_object_mut().unwrap().remove("protocol")),
        "missing field `protocol`",
    );
    refuses_release(|r| r["version"] = "0.0".into(), "unexpected end of input");
    refuses_release(|r| r["name"] = " ".into(), "the name is empty");
    refuses_release(
        |r| r["name"] = long(201),
        "the name is longer than 200 characters",
    );
    refuses_release(
        |r| r["summary"] = "two\nlines".into(),
        "the summary has a control character",
    );
    refuses_release(
        |r| r["description"] = long(5001),
        "the description is longer than 5000 characters",
    );
    refuses_release(|r| r["license"] = "".into(), "the license is empty");
    refuses_release(
        |r| r["tags"] = json!(["a", "a"]),
        "tag \"a\" is listed twice",
    );
    refuses_release(
        |r| r["tags"] = json!(["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11"]),
        "more than 10 tags",
    );
    refuses_release(
        |r| r["categories"] = json!(["a", "b", "c", "d"]),
        "more than 3 categories",
    );
    refuses_release(|r| r["categories"] = json!([]), "no categories");
    refuses_release(|r| r["actions"] = json!([]), "no actions");
    refuses_release(
        |r| r["actions"][0]["id"] = "com.other.act".into(),
        "does not start with the plugin ID",
    );
    refuses_release(
        |r| r["actions"][1] = r["actions"][0].clone(),
        "is listed twice",
    );
    refuses_release(
        |r| r["deckly"]["below"] = "0.0.6".into(),
        "no Deckly version fits",
    );
    refuses_release(|r| r["protocol"] = 0.into(), "protocol 0");
    refuses_release(
        |r| r["source"]["revision"] = "main".into(),
        "full commit hash",
    );
    refuses_release(
        |r| r["support_url"] = "http://example.com".into(),
        "is not an https address",
    );
}

#[test]
fn packages_must_be_exact_and_bounded() {
    let url = |url: &'static str| move |r: &mut Value| r["packages"][0]["url"] = url.into();
    let floating =
        "https://github.com/deckly-fixtures/sample-sky/releases/latest/download/a.decklyPlugin";
    refuses_release(url(floating), "is not a file of release v0.0.2");
    let other_tag =
        "https://github.com/deckly-fixtures/sample-sky/releases/download/latest/a.decklyPlugin";
    refuses_release(url(other_tag), "is not a file of release v0.0.2");
    let other_repository =
        "https://github.com/somebody/else/releases/download/v0.0.2/a.decklyPlugin";
    refuses_release(url(other_repository), "is not a file of release v0.0.2");
    let query =
        "https://github.com/deckly-fixtures/sample-sky/releases/download/v0.0.2/a?b.decklyPlugin";
    refuses_release(url(query), "is not a file of release v0.0.2");

    refuses_release(|r| r["packages"] = json!([]), "no packages");
    refuses_release(|r| r["packages"][0]["bytes"] = 0.into(), "size");
    refuses_release(|r| r["packages"][0]["bytes"] = 100_000_001.into(), "size");
    refuses_release(
        |r| r["packages"][0]["sha256"] = "A".repeat(64).into(),
        "SHA-256",
    );
}

#[test]
fn targets_must_be_known_and_unambiguous() {
    fn targets(r: &mut Value) -> &mut Value {
        &mut r["packages"][0]["targets"]
    }
    refuses_release(|r| *targets(r) = json!([]), "no targets");
    refuses_release(
        |r| targets(r)[1]["target"] = "aarch64-linux-android".into(),
        "unknown target",
    );
    refuses_release(
        |r| targets(r)[0] = json!({"target": "x86_64-unknown-linux-gnu"}),
        "names no desktop session",
    );
    refuses_release(
        |r| targets(r)[1]["sessions"] = json!(["x11"]),
        "has no desktop sessions",
    );
    refuses_release(
        |r| targets(r)[0]["sessions"] = json!(["x11", "x11"]),
        "is listed twice",
    );
    refuses_release(
        |r| targets(r)[2] = targets(r)[1].clone(),
        "x86_64-pc-windows-msvc is listed twice",
    );
}

#[test]
fn only_stable_versions_are_accepted() {
    for version in ["0.0.2-beta.1", "0.0.2+build"] {
        let registry = Registry::fixture();
        let path = registry.release(SKY, version);
        fs::rename(registry.release(SKY, "0.0.2"), &path).unwrap();
        edit(&path, |r| r["version"] = version.into());
        refuses(&registry, version, "is not a stable version");
    }
}

#[test]
fn images_must_match_their_record() {
    refuses_release(
        |r| r["media"]["icon"]["redistributable"] = false.into(),
        "no permission",
    );
    refuses_release(
        |r| r["media"]["icon"]["bytes"] = 137.into(),
        "icon.png does not match",
    );
    refuses_release(
        |r| r["media"]["icon"]["sha256"] = "0".repeat(64).into(),
        "icon.png does not match",
    );
    refuses_release(
        |r| r["media"]["icon"]["width"] = 65.into(),
        "icon.png is 64x64",
    );
    refuses_release(
        |r| r["media"]["icon"]["file"] = "gone.png".into(),
        "gone.png",
    );
    refuses_release(
        |r| r["media"]["icon"]["file"] = "../plugin.json".into(),
        "bad file name",
    );
    refuses_release(
        |r| r["media"]["icon"]["bytes"] = 512_001.into(),
        "the icon is larger than 512000 bytes",
    );
    refuses_release(|r| r["media"]["icon"]["width"] = 4097.into(), "4096 pixels");
    refuses_release(
        |r| r["media"]["screenshots"] = vec![r["media"]["icon"].clone(); 6].into(),
        "more than 5 screenshots",
    );

    let registry = Registry::fixture();
    let icon = registry.plugin(SKY).join("media/icon.png");
    fs::write(icon, b"<svg/>").unwrap();
    refuses(&registry, "0.0.1.json", "icon.png does not match");
}

#[test]
fn unreadable_files_are_refused() {
    let registry = Registry::fixture();
    let path = registry.release(SKY, "0.0.2");
    let original = fs::read_to_string(&path).unwrap();

    fs::write(&path, "{").unwrap();
    refuses(&registry, "0.0.2.json", "EOF while parsing");
    fs::write(
        &path,
        original.replacen('{', r#"{"id": "com.example.sky","#, 1),
    )
    .unwrap();
    refuses(&registry, "0.0.2.json", "duplicate field `id`");
    fs::write(&path, format!("{original}{}", " ".repeat(256 * 1024))).unwrap();
    refuses(&registry, "0.0.2.json", "larger than 262144 bytes");
    fs::write(&path, original).unwrap();

    fs::write(registry.plugin(SKY).join("notes.txt"), "").unwrap();
    refuses(&registry, "notes.txt", "unexpected file");
}

#[cfg(unix)]
#[test]
fn links_are_not_followed() {
    let registry = Registry::fixture();
    let path = registry.release(SKY, "0.0.2");
    let outside = registry.out("outside.json");
    fs::rename(&path, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    refuses(&registry, "0.0.2.json", "is not a regular file");

    let registry = Registry::fixture();
    let media = registry.plugin(SKY).join("media");
    fs::rename(&media, registry.out("media")).unwrap();
    std::os::unix::fs::symlink(registry.out("media"), &media).unwrap();
    refuses(&registry, "com.example.sky/media", "is not a folder");
}

#[cfg(unix)]
#[test]
fn rejected_directories_hide_their_children() {
    for folder in [
        "plugins/com.example.sky",
        "plugins/com.example.sky/media",
        "plugins/com.example.sky/releases",
        "plugins",
        "",
    ] {
        let registry = Registry::fixture();
        // Each read through the link would produce a child-specific error.
        let child = if folder.ends_with("media") {
            registry.plugin(SKY).join("media/icon.png")
        } else if folder.ends_with("releases") {
            registry.release(SKY, "0.0.1")
        } else {
            registry.plugin(SKY).join("plugin.json")
        };
        fs::write(child, b"not a record or image").unwrap();
        let dir = registry.root().join(folder);
        let target = registry.out("moved");
        fs::rename(&dir, &target).unwrap();
        std::os::unix::fs::symlink(&target, dir.components().as_path()).unwrap();

        let errors = deckly_registry::load(&registry.root().join("")).unwrap_err();
        assert_eq!(errors.len(), 1, "{folder}: {errors:?}");
        assert!(errors[0].contains("is not a folder"), "{errors:?}");
    }
}

#[cfg(unix)]
#[test]
fn copying_rechecks_media_directories() {
    let registry = Registry::fixture();
    let snapshot = deckly_registry::load(&registry.root()).unwrap();
    let media = registry.plugin(SKY).join("media");
    let target = registry.out("moved");
    fs::rename(&media, &target).unwrap();
    std::os::unix::fs::symlink(target, media).unwrap();
    let error = deckly_registry::write(&snapshot, &registry.out("out")).unwrap_err();
    assert!(error.contains("is not a folder"), "{error}");
}

#[test]
fn an_oversized_plugin_id_stops_before_releases_and_identity_claims() {
    let registry = Registry::fixture();
    edit(&registry.plugin(DICE).join("plugin.json"), |p| {
        p["id"] = "x".repeat(1024).into();
        p["publisher"]["id"] = "example-sky-labs".into();
    });
    fs::write(registry.release(DICE, "0.0.9"), "{").unwrap();
    let errors = deckly_registry::load(&registry.root()).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("bad plugin ID") && errors[0].len() < 512);
}

#[test]
fn invalid_releases_do_not_claim_packages_or_check_images() {
    fn check(change: impl FnOnce(&mut Value), problem: &str) {
        let registry = Registry::fixture();
        // A later valid release uses the same package hash.
        edit(&registry.release(SKY, "0.0.2"), |r| {
            r["packages"][0]["sha256"] = "a".repeat(64).into();
        });
        edit_only(&registry.release(SKY, "0.0.1"), |r| {
            r["packages"][0]["sha256"] = "a".repeat(64).into();
            r["media"]["icon"]["file"] = "missing.png".into();
            change(r);
        });
        let errors = deckly_registry::load(&registry.root()).unwrap_err();
        assert_eq!(errors.len(), 1, "{problem}");
        assert!(errors[0].contains(problem) && errors[0].len() < 512);
    }
    check(
        |r| r["version"] = format!("0.0.1+{}", "x".repeat(1024)).into(),
        "not a stable version",
    );
    check(
        |r| r["packages"] = vec![r["packages"][0].clone(); 17].into(),
        "more than 16 packages",
    );
    check(|r| r["id"] = "x".repeat(1024).into(), "bad plugin ID");
}

#[test]
fn the_registry_stops_decoding_at_the_list_limit() {
    refuses_release(
        |r| {
            let mut images = vec![r["media"]["icon"].clone(); 5];
            images.push(Value::Null);
            r["media"]["screenshots"] = images.into();
        },
        "more than 5 screenshots",
    );
}

#[test]
fn malformed_records_have_a_bounded_report() {
    let registry = Registry::fixture();
    for i in 0..105 {
        fs::write(
            registry.release(SKY, &format!("1.0.{i}")),
            format!(r#"{{"{}":0}}"#, "x".repeat(2048)),
        )
        .unwrap();
    }
    let errors = deckly_registry::load(&registry.root()).unwrap_err();
    assert_eq!(errors.len(), 100);
    assert!(errors.iter().all(|e| e.len() <= 1024));
}

#[test]
fn registry_requires_stable_deckly_bounds() {
    for bound in ["below", "min"] {
        for version in ["0.0.6+build", "0.0.6-beta"] {
            refuses_release(
                |r| {
                    r["deckly"] = json!({"min":"0.0.4", "below":"0.0.9"});
                    r["deckly"][bound] = version.into();
                },
                "not a stable version",
            );
        }
    }
}

#[test]
fn a_record_must_be_where_its_identity_says() {
    refuses_release(|r| r["version"] = "0.0.4".into(), "belongs in 0.0.4.json");
    refuses_release(|r| r["id"] = DICE.into(), "is for com.example.dice");
    refuses_release(
        |r| r["source"]["repository"] = "https://github.com/somebody/else".into(),
        "is not the plugin's repository",
    );
    let registry = Registry::fixture();
    edit(&registry.plugin(SKY).join("plugin.json"), |p| {
        p["id"] = "com.example.other".into()
    });
    refuses(
        &registry,
        "com.example.sky/plugin.json",
        "is for com.example.other",
    );
}

#[test]
fn plugin_ids_and_badges_must_agree() {
    let registry = Registry::fixture();
    edit(&registry.plugin(SKY).join("plugin.json"), |p| {
        p["badge"] = "deckly".into()
    });
    refuses(
        &registry,
        "com.example.sky/plugin.json",
        "reserved for com.deckly.",
    );
    let registry = Registry::fixture();
    edit(&registry.plugin(CLOCK).join("plugin.json"), |p| {
        p["badge"] = "community".into()
    });
    refuses(
        &registry,
        "com.deckly.sample-clock/plugin.json",
        "reserved for com.deckly.",
    );
}

/// Copies the sky plugin under another ID, with its own actions.
fn copy_sky(registry: &Registry, id: &str) {
    copy(&registry.plugin(SKY), &registry.plugin(id));
    edit(&registry.plugin(id).join("plugin.json"), |p| {
        p["id"] = id.into()
    });
    for version in ["0.0.1", "0.0.2", "0.0.3"] {
        edit(&registry.release(id, version), |r| {
            r["id"] = id.into();
            for (i, action) in r["actions"].as_array_mut().unwrap().iter_mut().enumerate() {
                action["id"] = format!("{id}.action-{i}").into();
            }
        });
    }
}

#[test]
fn two_plugins_cannot_claim_the_same_identity() {
    let registry = Registry::fixture();
    copy_sky(&registry, "com.example.sky2");
    refuses(
        &registry,
        "com.example.sky2/releases/0.0.1.json",
        "the same package as com.example.sky 0.0.1",
    );

    let registry = Registry::fixture();
    edit(&registry.plugin(DICE).join("plugin.json"), |p| {
        p["publisher"]["id"] = "example-sky-labs".into();
    });
    refuses(
        &registry,
        "com.example.sky/plugin.json",
        "has another name in com.example.dice",
    );

    let registry = Registry::fixture();
    let sky = "https://github.com/Deckly-Fixtures/Sample-Sky";
    edit(&registry.plugin(DICE).join("plugin.json"), |p| {
        p["repository"] = sky.into()
    });
    refuses(
        &registry,
        "com.example.sky/plugin.json",
        "belongs to another publisher in com.example.dice",
    );

    // An ID that is a prefix of another must not share its actions.
    let registry = Registry::fixture();
    copy_sky(&registry, "com.example.sky.extra");
    edit(&registry.release(SKY, "0.0.1"), |r| {
        r["actions"][0]["id"] = "com.example.sky.extra.action-0".into();
    });
    refuses(
        &registry,
        "com.example.sky.extra/releases/0.0.1.json",
        "is an action of com.example.sky",
    );
}

/// Plugin folders on Windows and macOS ignore case.
#[cfg(target_os = "linux")]
#[test]
fn plugin_ids_that_differ_only_in_case_conflict() {
    let registry = Registry::fixture();
    copy_sky(&registry, "com.example.Sky");
    refuses(
        &registry,
        "com.example.sky/plugin.json",
        "differs from com.example.Sky only in case",
    );
}

#[test]
fn two_versions_cannot_share_a_package() {
    let registry = Registry::fixture();
    let mut package = Value::Null;
    edit(&registry.release(SKY, "0.0.1"), |r| {
        package = r["packages"][0]["sha256"].clone()
    });
    edit(&registry.release(SKY, "0.0.2"), |r| {
        r["packages"][0]["sha256"] = package
    });
    refuses(
        &registry,
        "0.0.2.json",
        "the same package as com.example.sky 0.0.1",
    );
}

#[test]
fn independent_problems_are_reported_together() {
    let registry = Registry::fixture();
    edit(&registry.release(SKY, "0.0.1"), |r| {
        r["name"] = "".into();
        r["license"] = "".into();
    });
    edit(&registry.release(DICE, "0.0.9"), |r| {
        r["tags"] = json!(["a", "a"])
    });
    let run = registry.validate();
    for problem in ["the name is empty", "the license is empty", "tag \"a\""] {
        assert!(run.stderr.contains(problem), "{}", run.stderr);
    }
}
