//! Checking one submitted release.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod submitted;

use common::*;
use deckly_registry::submission::{self, Check, Failure, MARKER, Status};
use serde_json::json;
use std::fs;
use std::path::Path;
use submitted::*;

/// A good submission with one thing changed.
fn with(change: impl FnOnce(&mut Submission)) -> Submission {
    let mut submission = Submission::good();
    change(&mut submission);
    submission
}

/// A good submission with other entries in its package.
fn with_files(change: impl FnOnce(&mut Vec<File>)) -> Submission {
    let mut entries = files();
    change(&mut entries);
    with(|s| s.package(&zip(&entries)))
}

fn with_manifest(change: impl FnOnce(&mut serde_json::Value)) -> Submission {
    let mut value = manifest();
    change(&mut value);
    with(|s| s.package(&zip(&files_with(&value))))
}

#[test]
fn a_good_submission_has_one_complete_report() {
    let submission = Submission::good().open();
    submission.warned(Check::Access, "new access: Network: alerts.example.com");
    let report = submission.check_pull();
    assert_eq!(report.blockers.count, 0, "{:?}", report.blockers);
    assert_eq!(report.warnings.count, 1, "{:?}", report.warnings);
    assert!(report.checks.iter().all(|(check, status)| {
        *status
            == if *check == Check::Access {
                Status::Warnings
            } else {
                Status::Passed
            }
    }));

    // The example in the documentation is this report. To update it, run
    // with UPDATE_EXAMPLE=1 and read the difference.
    let text = report.markdown();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/submission-report.md");
    if std::env::var_os("UPDATE_EXAMPLE").is_some() {
        fs::write(&example, &text).unwrap();
    }
    let expected = fs::read_to_string(&example).unwrap().replace('\r', "");
    assert_eq!(text, expected);
    assert!(text.starts_with(MARKER));

    // A new run replaces the report and does not change a byte of it.
    let out = submission.registry.out("report");
    submission::write(&report, &out).unwrap();
    let first = tree(&out);
    submission::write(&submission.check_pull(), &out).unwrap();
    assert_eq!(tree(&out), first);
    assert_eq!(
        first.keys().collect::<Vec<_>>(),
        ["report.json", "report.md"]
    );
    let json: serde_json::Value = serde_json::from_slice(&first["report.json"]).unwrap();
    assert_eq!(json["blockers"]["count"], 0);
    assert_eq!(json["facts"]["targets"].as_array().unwrap().len(), 3);
}

#[test]
fn the_candidate_number_follows_every_submitted_file() {
    let one = Submission::good().check().candidate;
    assert_eq!(one, Submission::good().check().candidate);
    let other = with(|s| s.edit(|r| r["summary"] = "Another line.".into()));
    assert_ne!(one, other.check().candidate);
}

#[test]
fn a_submission_is_one_pending_release_and_nothing_else() {
    use Check::Record;
    let none = with(|s| fs::remove_file(s.submitted.release(SKY, "0.0.4")).unwrap());
    none.blocked(Record, "this one adds or changes 0");
    let two = with(|s| {
        edit(&s.submitted.release(DICE, "0.0.9"), |r| {
            r["review"] = "pending".into()
        })
    });
    two.blocked(Record, "this one adds or changes 2");

    for path in [
        "policy.json",
        "plugins/com.example.dice/plugin.json",
        "tool.rs",
    ] {
        let more = with(|s| fs::write(s.submitted.root().join(path), "{}").unwrap());
        more.blocked(Record, &format!("{path}: does not belong to the release"));
    }
    let removed = with(|s| fs::remove_file(s.submitted.root().join("policy.json")).unwrap());
    removed.blocked(Record, "policy.json: removed");

    with(|s| s.edit(|r| r["review"] = "approved".into())).blocked(Record, "only a maintainer");
    with(|s| s.edit(|r| r["surprise"] = 1.into())).blocked(Record, "unknown field `surprise`");
    with(|s| s.edit(|r| r["tags"] = vec!["x"; 11].into())).blocked(Record, "more than 10 tags");
    with(|s| s.edit(|r| r["description"] = "x".repeat(5001).into()))
        .blocked(Record, "longer than 5000 characters");
    with(|s| s.edit(|r| r["packages"][0]["bytes"] = 100_000_001.into()))
        .blocked(Record, "size is not 1 to 100000000");
}

#[test]
fn a_decided_version_cannot_be_submitted_again() {
    let again = with(|s| {
        fs::remove_file(s.submitted.release(SKY, "0.0.4")).unwrap();
        // The maintainers rejected 0.0.3.
        edit(&s.submitted.release(SKY, "0.0.3"), |r| {
            r["review"] = "pending".into();
            r["source"]["revision"] = COMMIT.into();
        });
    });
    again.blocked(Check::Record, "already decided");
}

#[test]
fn nothing_outside_is_asked_about_a_record_that_is_not_valid() {
    let bad = with(|s| s.edit(|r| r["source"]["revision"] = "../../x".into()));
    let report = bad.blocked(Check::Record, "full commit hash");
    assert!(bad.outside.asked.borrow().is_empty());
    // The other checks did not run, and the report says so.
    let open = |s: &Status| *s == Status::NotFinished;
    assert!(report.checks.iter().all(|(_, status)| open(status)));
}

#[test]
fn the_publisher_owns_the_id_and_the_repository() {
    use Check::Publisher;
    let good = Submission::good();
    assert_eq!(good.check_by(200).blockers.count, 0);
    let stranger = good.check_by(999);
    assert!(
        stranger.blockers.first[0]
            .text
            .contains("account 999 may not submit")
    );

    let plugin = |change: fn(&mut serde_json::Value)| {
        with(|s| edit(&s.submitted.plugin(SKY).join("plugin.json"), change))
    };
    plugin(|p| p["publisher"] = json!({"id": "newcomer", "name": "Newcomer"})).blocked(
        Check::Record,
        "moving a plugin needs a separate transfer review",
    );
    plugin(|p| p["publisher"]["name"] = "Sky Labs".into()).warned(Publisher, "name was");
    // Only com.deckly.* has the Deckly badge.
    plugin(|p| p["badge"] = "deckly".into()).blocked(Check::Record, "Deckly badge is reserved");

    let repository = |change: fn(&mut serde_json::Value)| with(|s| s.change_answer("", change));
    // Someone else registered the abandoned name.
    repository(|r| r["owner"]["id"] = 666.into())
        .blocked(Publisher, "belongs to GitHub account 666");
    repository(|r| r["full_name"] = "deckly-fixtures/moved".into()).blocked(
        Publisher,
        "GitHub calls the repository deckly-fixtures/moved",
    );
    repository(|r| r["private"] = true.into()).blocked(Publisher, "not public");
    repository(|r| r["fork"] = true.into()).warned(Publisher, "is a fork");
    repository(|r| r["archived"] = true.into()).warned(Publisher, "is archived");
}

/// Moves the submission to a listing the registry does not have yet.
fn new_listing(id: &str, badge: &str) -> Submission {
    with(|s| {
        fs::remove_file(s.submitted.release(SKY, "0.0.4")).unwrap();
        let from = s.registry.plugin(SKY);
        let to = s.submitted.plugin(id);
        copy(&from.join("media"), &to.join("media"));
        fs::create_dir_all(to.join("releases")).unwrap();
        fs::copy(from.join("plugin.json"), to.join("plugin.json")).unwrap();
        edit(&to.join("plugin.json"), |p| {
            p["id"] = id.into();
            p["badge"] = badge.into();
        });
        let record = s.submitted.release(id, "0.0.2");
        fs::copy(s.registry.release(SKY, "0.0.2"), &record).unwrap();
        edit(&record, |r| {
            r["id"] = id.into();
            r["review"] = "pending".into();
            r["source"]["revision"] = COMMIT.into();
            r["actions"] = json!([{"id": format!("{id}.a"), "name": "A"}]);
            r["packages"][0]["sha256"] = "e".repeat(64).into();
            r["packages"][0]["url"] = "https://github.com/deckly-fixtures/sample-sky/releases/download/v0.0.2/new.decklyPlugin".into();
        });
    })
}

#[test]
fn a_new_id_stays_out_of_the_namespaces_of_others() {
    use Check::Publisher;
    new_listing("com.deckly.sky", "deckly").blocked(Publisher, "the project's own");
    new_listing("com.example.Dice.extra", "community")
        .blocked(Publisher, "shares a namespace with com.example.dice");
    let newcomer = new_listing("com.example.sun", "community");
    let folder = newcomer.submitted.plugin("com.example.sun");
    for file in ["plugin.json", "releases/0.0.2.json"] {
        let file = folder.join(file);
        let text = fs::read_to_string(&file).unwrap();
        let text = text.replace(REPOSITORY, "newcomer/sun");
        fs::write(&file, text.replace("example-sky-labs", "newcomer")).unwrap();
    }
    newcomer.blocked(
        Publisher,
        "no maintainer has confirmed the publisher newcomer",
    );
    let fine = new_listing("com.example.sun", "community").check();
    assert!(!fine.blockers.first.iter().any(|b| b.check == Publisher));
    assert!(
        fine.warnings
            .first
            .iter()
            .any(|w| w.text.contains("new listing"))
    );
}

#[test]
fn the_license_is_open_and_in_the_source() {
    use Check::License;
    let license = |text: &'static str| {
        let mut value = manifest();
        value["license"] = text.into();
        with(|s| {
            s.package(&zip(&files_with(&value)));
            s.edit(|r| r["license"] = text.into());
        })
    };
    license("MIT OR Apache-2.0").warned(License, "GitHub takes the source's license file for MIT");
    license("BUSL-1.1").blocked(License, "not an open license");
    license("MIT AND CC-BY-NC-4.0").blocked(License, "not an open license");
    license("free for everyone").blocked(License, "not an SPDX license expression");

    let path = format!("/license?ref={COMMIT}");
    with(|s| s.fail(&path, Failure::Missing)).blocked(License, "does not exist");
    with(|s| s.answer(&path, json!({"license": {"spdx_id": "NOASSERTION"}})))
        .warned(License, "does not recognize");
}

#[test]
fn the_release_is_the_recorded_one() {
    use Check::{Package, Release};
    let release = "/releases/tags/v0.0.4";
    let asset = "/releases/assets/9001";
    with(|s| s.fail("/git/ref/tags/v0.0.4", Failure::Missing))
        .blocked(Release, "the tag v0.0.4 does not exist");
    with(|s| {
        let other = json!({"object": {"sha": "9".repeat(40), "type": "commit"}});
        s.answer("/git/ref/tags/v0.0.4", other);
    })
    .blocked(Release, "names commit 9999");
    with(|s| s.fail(release, Failure::Missing))
        .blocked(Release, "the release v0.0.4 does not exist");
    with(|s| s.change_answer(release, |r| r["prerelease"] = true.into()))
        .blocked(Release, "pre-release");
    with(|s| s.change_answer(release, |r| r["immutable"] = false.into()))
        .warned(Release, "not immutable");

    let changed = |change: fn(&mut serde_json::Value)| {
        with(|s| s.change_answer(release, |r| change(&mut r["assets"][0])))
    };
    changed(|a| a["browser_download_url"] = "https://github.com/x".into())
        .blocked(Package, "no file at the recorded address");
    changed(|a| a["size"] = 5.into()).blocked(Package, "another size: 5");
    changed(|a| a["digest"] = "sha256:00".into()).blocked(Package, "another SHA-256");
    // GitHub's own number is optional; the bytes always count.
    let swapped = with(|s| {
        s.change_answer(release, |r| r["assets"][0]["digest"] = json!(null));
        let key = format!("repos/{REPOSITORY}{asset}");
        let bytes = s.outside.github.get_mut(&key).unwrap().as_mut().unwrap();
        bytes[50] ^= 1;
    });
    let report = swapped.blocked(Package, "another SHA-256");
    // Other bytes than the recorded ones are not looked at.
    let archive = report.checks.iter().find(|(c, _)| *c == Check::Archive);
    assert_eq!(archive.unwrap().1, Status::NotFinished);
}

#[test]
fn the_package_was_built_by_an_approved_workflow() {
    use Check::Provenance;
    let evidence = |change: fn(&mut (deckly_verify_build::Provenance, String))| {
        with(|s| change(s.outside.evidence.as_mut().unwrap()))
    };
    evidence(|e| e.1 = "deckly-fixtures/sample-sky/.github/workflows/own.yml@main".into())
        .blocked(Provenance, "it was built by deckly-fixtures/sample-sky");
    evidence(|e| e.0.package_sha256 = "0".repeat(64)).blocked(Provenance, "about another file");
    evidence(|e| e.0.repository_id = "1".into()).blocked(Provenance, "repository number 1");
    with(|s| s.outside.evidence = Err("GitHub has no valid evidence".into()))
        .blocked(Provenance, "no valid evidence");
}

#[test]
fn hostile_archives_are_refused() {
    use Check::Archive;
    let add = |name: &str, mode| {
        let entry = file(name, "x", mode);
        with_files(|f| f.push(entry))
    };
    let plain = 0o100_644;
    for (name, problem) in [
        ("com.example.sky/../evil", "leaves the plugin folder"),
        ("/etc/evil", "leaves the plugin folder"),
        ("com.example.sky//evil", "empty part"),
        ("com.example.sky\\evil", "Windows does not allow"),
        ("com.example.sky/C:evil", "Windows does not allow"),
        ("com.example.sky/a\nb", "Windows does not allow"),
        ("com.example.sky/aux.txt", "reserves"),
        ("com.example.sky/evil.", "reserves"),
        ("evil.txt", "outside the plugin folder"),
        ("com.example.other/evil", "outside the plugin folder"),
        ("com.example.sky/assets/sky.svg", "in the archive twice"),
        ("com.example.sky/assets/Sky.svg", "differ only in case"),
        ("com.example.sky/Assets/new.svg", "differ only in case"),
        ("com.example.sky/assets", "in the archive twice"),
        ("com.example.sky/assets/sky.svg/new", "in the archive twice"),
    ] {
        add(name, plain).blocked(Archive, problem);
    }
    add(&format!("com.example.sky/{}x", "a/".repeat(40)), plain)
        .blocked(Archive, "nested too deep");
    add(&format!("com.example.sky/{}", "a".repeat(300)), plain).blocked(Archive, "too long");
    add("com.example.sky/link", 0o120_777).blocked(Archive, "is a link");
    add("com.example.sky/pipe", 0o010_644).blocked(Archive, "not a plain file");
    with_files(|f| f[1].flags = 1).blocked(Archive, "is encrypted");
    // A second name in an extra field, for programs that read it.
    let second = with_files(|f| {
        let mut field = vec![0x75, 0x70, 10, 0, 1];
        field.extend(crc32(f[1].name.as_bytes()).to_le_bytes());
        field.extend(b"other");
        f[1].extra = field;
    });
    let report = second.check();
    assert!(
        report.blockers.first.iter().any(|b| b.check == Archive),
        "{report:?}"
    );

    let good = zip(&files());
    with(|s| s.package(b"not a zip")).blocked(Archive, "not a plain zip archive");
    with(|s| s.package(&good[..good.len() - 1])).blocked(Archive, "not a plain zip archive");
    with(|s| s.package(&[b"#!/bin/sh\n", &good[..]].concat())).blocked(Archive, "not a plain zip");
    with(|s| s.package(&[&good[..], b"more"].concat())).blocked(Archive, "not a plain zip");
}

#[test]
fn archives_that_unpack_too_large_are_refused() {
    let claims = with_files(|f| f[1].claimed = Some(300_000_001));
    claims.blocked(Check::Archive, "larger than 300000000 bytes when unpacked");

    // A bomb that claims to be small.
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("com.example.sky/bomb", options).unwrap();
    for _ in 0..301 {
        std::io::Write::write_all(&mut writer, &[0; 1_000_000]).unwrap();
    }
    let mut bomb = writer.finish().unwrap().into_inner();
    assert!(bomb.len() < 1_000_000);
    let list = bomb.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    bomb[list + 24..list + 28].copy_from_slice(&1000u32.to_le_bytes());
    let report = with(|s| s.package(&bomb)).check();
    let archive = report
        .blockers
        .first
        .iter()
        .find(|b| b.check == Check::Archive);
    let text = &archive.unwrap().text;
    assert!(
        text.contains("when unpacked") || text.contains("cannot be unpacked"),
        "{text}"
    );
}

#[test]
fn the_manifest_says_what_the_record_says() {
    use Check::Manifest;
    let sets = |key: &'static str, value: serde_json::Value| with_manifest(|m| m[key] = value);
    sets("id", "com.example.other".into()).blocked(Manifest, "manifest's ID");
    sets("version", "0.0.5".into()).blocked(Manifest, "manifest's version");
    sets("name", "Real Sky".into()).blocked(Manifest, "manifest's name");
    sets("license", "GPL-3.0-only".into()).blocked(Manifest, "manifest's license");
    sets("protocol", 2.into()).blocked(Manifest, "protocol is 2");
    sets("actions", json!([])).blocked(Manifest, "com.example.sky.radar is not in the manifest");
    sets("icon", "assets/none.svg".into()).blocked(Manifest, "\"assets/none.svg\" is missing");
    sets("author", "Somebody".into()).warned(Manifest, "author is \"Somebody\"");
    with_manifest(|m| m["actions"][0]["name"] = "Other".into()).blocked(Manifest, "is named");
    with_manifest(|m| m["actions"][0]["id"] = "com.example.dice.roll".into())
        .blocked(Manifest, "com.example.dice.roll is not in the record");
    with_manifest(|m| {
        m["programs"]["x86_64-apple-darwin"] = "bin/macos/sky".into();
    })
    .blocked(
        Manifest,
        "program for x86_64-apple-darwin is not in the record",
    );
    with_manifest(|m| {
        drop(
            m["programs"]
                .as_object_mut()
                .unwrap()
                .remove("aarch64-apple-darwin"),
        )
    })
    .blocked(Manifest, "it has no program for aarch64-apple-darwin");
    with_manifest(|m| m["programs"]["aarch64-apple-darwin"] = "../sky".into())
        .blocked(Check::Archive, "leaves the plugin folder");
    with_files(|f| drop(f.remove(0)))
        .blocked(Check::Archive, "has no com.example.sky/deckly-plugin");
}

#[test]
fn every_target_has_its_program() {
    use Check::Manifest;
    with_files(|f| drop(f.remove(3))).blocked(Manifest, "\"bin/windows/sky.exe\", is missing");
    with_files(|f| f[3].bytes = elf()).blocked(Manifest, "is not a program for x86_64-pc-windows");
    with_files(|f| f[4].bytes[4] = 7).blocked(Manifest, "is not a program for aarch64-apple");
    with_files(|f| f[2].bytes.clear())
        .blocked(Manifest, "is not a program for x86_64-unknown-linux");
    with_files(|f| f[2].mode = 0o100_644).warned(Manifest, "not marked as executable");
    with_files(|f| f.push(file("com.example.sky/run.sh", "#!/bin/sh", 0o100_755)))
        .warned(Check::Archive, "\"run.sh\" is a program or script");
}

#[test]
fn images_are_decoded_and_used() {
    use Check::Images;
    let icon = |bytes: Vec<u8>, change: fn(&mut serde_json::Value)| {
        with(|s| {
            let path = s.submitted.plugin(SKY).join("media/new.png");
            fs::write(path, &bytes).unwrap();
            s.edit(|r| {
                let icon = &mut r["media"]["icon"];
                icon["file"] = "new.png".into();
                icon["bytes"] = bytes.len().into();
                icon["sha256"] = deckly_catalog::sha256(&bytes).into();
                change(icon);
            });
        })
    };
    let good = fs::read(Registry::fixture().plugin(SKY).join("media/icon.png")).unwrap();
    assert_eq!(icon(good.clone(), |_| ()).check().blockers.count, 0);
    icon(good.clone(), |i| i["width"] = 65.into()).blocked(Images, "is 64x64, not 65x64");
    icon(good.clone(), |i| i["sha256"] = "0".repeat(64).into()).blocked(Images, "does not match");
    icon(good.clone(), |i| i["redistributable"] = false.into()).blocked(Images, "no permission");
    icon(good.clone(), |i| i["width"] = 5000.into()).blocked(Check::Record, "4096 pixels");
    // The header is right, the pixels are not.
    let mut broken = good.clone();
    let middle = broken.len() / 2;
    broken[middle] ^= 0xff;
    icon(broken, |_| ()).blocked(Images, "not a valid PNG");
    icon(good[..good.len() - 20].to_vec(), |_| ()).blocked(Images, "media/new.png");
    icon([&good[..], b"PK"].concat(), |_| ()).blocked(Images, "data after the image");

    with(|s| s.edit(|r| r["media"]["icon"]["file"] = "none.png".into()))
        .blocked(Images, "media/none.png");
    with(|s| {
        fs::write(s.submitted.plugin(SKY).join("media/extra.png"), "x").unwrap();
    })
    .blocked(Images, "media/extra.png: the release does not use it");
}

#[test]
fn access_is_compared_with_the_published_release() {
    let report = with(|s| {
        s.edit(|r| {
            r["access"] = json!([{"what": "Network: *", "why": "Everything."}]);
            r["paid_services"] = json!(["Sky Plus"]);
        });
    })
    .warned(Check::Access, "new access: Network: *");
    assert!(
        report
            .warnings
            .first
            .iter()
            .any(|w| w.text == "new paid service: Sky Plus")
    );
    let text = report.markdown();
    assert!(
        text.contains("| removed |") && text.contains("| **new** |"),
        "{text}"
    );

    with(|s| s.edit(|r| r["access"][0]["why"] = "Other.".into()))
        .warned(Check::Access, "another reason for access");
    with(|s| s.edit(|r| r["access"] = json!([]))).warned(Check::Access, "declares no access");
}

fn notice(name: &str, id: &str, title: &str) -> serde_json::Value {
    json!({"package": {"name": name, "version": "1.1.0"}, "advisory": {"id": id, "title": title}})
}

#[test]
fn dependencies_come_from_the_source_commit() {
    use Check::Dependencies;
    let text = Submission::good().check().markdown();
    for change in [
        "added sunrise",
        "removed moonrise",
        "changed deckly&#45;sdk",
    ] {
        assert!(text.contains(change), "{change} in {text}");
    }
    with(|s| s.outside.vulnerabilities = vec![notice("sunrise", "RUSTSEC-2099-0001", "Burns")])
        .blocked(Dependencies, "sunrise 1.1.0: RUSTSEC-2099-0001: Burns");
    with(|s| {
        let list = [notice("sunrise", "RUSTSEC-2099-0002", "Left alone")];
        s.outside.warnings = json!({"unmaintained": list, "yanked": [
            {"package": {"name": "deckly-sdk", "version": "0.0.2"}, "advisory": null}
        ]});
    })
    .warned(
        Dependencies,
        "sunrise 1.1.0: unmaintained RUSTSEC-2099-0002: Left alone",
    );
    with(|s| {
        s.lockfile(
            COMMIT,
            "sub/Cargo.lock",
            &lock(&[("x", "1.0.0", "git+https://e.example/x#1")]),
        )
    })
    .warned(Dependencies, "not from crates.io");
    with(|s| s.lockfile(COMMIT, "Cargo.toml", b"")).blocked(
        Dependencies,
        "Cargo.lock at the source commit does not exist",
    );
    with(|s| s.lockfile(COMMIT, "Cargo.lock", b"package = 1"))
        .blocked(Dependencies, "could not check Cargo.lock");
    with(|s| {
        s.fail(
            &format!("/git/trees/{OLD_COMMIT}?recursive=1"),
            Failure::Missing,
        )
    })
    .warned(Dependencies, "could not compare");
}

#[test]
fn a_check_that_could_not_run_blocks() {
    let broken = || Failure::NotRun("no network".into());
    let tree = format!("/git/trees/{COMMIT}?recursive=1");
    let license = format!("/license?ref={COMMIT}");
    for (path, check) in [
        ("", Check::Publisher),
        ("/git/ref/tags/v0.0.4", Check::Release),
        ("/releases/tags/v0.0.4", Check::Release),
        ("/releases/assets/9001", Check::Package),
        (&license, Check::License),
        (&tree, Check::Dependencies),
    ] {
        let report = with(|s| s.fail(path, broken())).blocked(check, "no network");
        let status = report.checks.iter().find(|(c, _)| *c == check).unwrap().1;
        assert_eq!(status, Status::NotFinished, "{path}");
        assert!(report.markdown().contains("**not finished**"));
    }
    with(|s| s.outside.audit_error = Some("cannot run cargo-audit".into()))
        .blocked(Check::Dependencies, "cannot run cargo-audit");
    with(|s| s.outside.audit_ignores = json!(["RUSTSEC-2099-0001"]))
        .blocked(Check::Dependencies, "did not look at all packages");
    with(|s| s.change_answer(&tree, |t| t["truncated"] = true.into()))
        .blocked(Check::Dependencies, "too many files");
}

#[test]
fn hostile_texts_do_not_become_markdown() {
    let hostile = "@deckly-app/all <script> [x](https://evil.example) | #1";
    let report = with(|s| {
        s.edit(|r| {
            r["summary"] = hostile.into();
            r["access"][0]["what"] = hostile.into();
        });
    })
    .check();
    let text = report.markdown();
    for raw in [
        "@deckly-app",
        "<script",
        "](https://evil",
        "evil.example",
        " #1",
    ] {
        assert!(!text.contains(raw), "{raw} in {text}");
    }
}

#[test]
fn an_unusable_registry_is_an_error_and_not_a_report() {
    for policy in ["{", "{\"builders\": [], \"publishers\": {}}"] {
        let bad = with(|s| fs::write(s.registry.root().join("policy.json"), policy).unwrap());
        let result = submission::check(
            &bad.registry.root(),
            &bad.submitted.root(),
            SUBMITTER,
            &bad.outside,
        );
        assert!(result.unwrap_err().contains("policy.json"));
    }
}

/// The real program without the programs it asks: every such check blocks.
#[test]
fn the_command_writes_the_report_and_fails_on_blockers() {
    let submission = Submission::good();
    let out = submission.registry.out("report");
    let run = |submitter: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_deckly-registry"))
            .arg("check")
            .args([
                submission.registry.root(),
                submission.submitted.root(),
                out.clone(),
            ])
            .args(["--submitter", submitter])
            .env("PATH", "")
            .output()
            .unwrap()
    };
    assert_eq!(run("@me").status.code(), Some(2));
    assert!(!out.exists());
    let run = run("201");
    assert_eq!(run.status.code(), Some(1));
    assert!(
        String::from_utf8(run.stderr)
            .unwrap()
            .contains("cannot run gh")
    );
    let text = fs::read_to_string(out.join("report.md")).unwrap();
    assert!(text.starts_with(MARKER) && text.contains("**Blocked**"));
}
