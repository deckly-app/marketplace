//! The whole path with throwaway keys: make them, sign, publish, and read the
//! result with Deckly's client.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
#[path = "../../deckly-registry/tests/http/mod.rs"]
mod http;

use common::*;
use deckly_trust::testing::Authority;
use http::Server;
use serde_json::Value;
use std::fs;

fn json(market: &Market, path: &str) -> Value {
    serde_json::from_str(&market.text(path)).unwrap()
}

/// The generation and the timestamp's version in a site folder.
fn numbers(market: &Market, site: &str) -> (u64, u64) {
    let timestamp = json(market, &format!("{site}/trust/timestamp.json"));
    let version = timestamp["signed"]["version"].as_u64().unwrap();
    let snapshot = json(market, &format!("{site}/trust/{version}.snapshot.json"));
    let generation = &snapshot["signed"]["meta"]["catalog-publisher.json"]["version"];
    (generation.as_u64().unwrap(), version)
}

#[test]
fn a_catalog_is_signed_published_and_read_over_http() {
    let market = Market::published();
    assert_eq!(numbers(&market, "site"), (1, 1));
    let checked = market.run("check trust --pinned").success();
    assert!(
        checked.contains("environment: test\nroots: 1\n"),
        "{checked}"
    );
    let read = market.run("verify trust site").success();
    assert!(read.contains("accepted by a new client"), "{read}");
    let server = Server::start(&market.path("site"));
    let line = format!("verify trust http://{} --deployed site", server.addr);
    let over_http = market.run(&line).success();
    assert_eq!(over_http, read);
    let asked = server.take_requests();
    for folder in ["/details/", "/media/", "/trust/1.root.json"] {
        assert!(asked.iter().any(|path| path.starts_with(folder)));
    }

    // What `generate --previous` gets is what was generated.
    market.run("current site last-good").success();
    for file in ["catalog.json", "revocations.json"] {
        assert_eq!(
            market.text(&format!("last-good/{file}")),
            market.text(&format!("one/{file}"))
        );
    }
    market.run("current site last-good").refused("last-good");

    // The same catalog again: new dates, the same generation.
    market.copy("site", "before");
    market.sign("one", "site", "signed-two", "").success();
    market.publish("one", "signed-two", "site").unwrap();
    assert_eq!(numbers(&market, "site"), (1, 2));
    market.run("verify trust site --before before").success();

    // Another catalog: the next generation, above every used number.
    market.generate_empty("empty");
    market.sign("empty", "site", "signed-three", "").success();
    market.publish("empty", "signed-three", "site").unwrap();
    assert_eq!(numbers(&market, "site"), (3, 3));
    let read = market.run("verify trust site --before before").success();
    assert!(read.contains("client that read the publication before"));
    // A site before that cannot be read checks nothing, and is an error.
    market
        .run("verify trust site --before nothing")
        .refused("the publication before: ");
    // Clients that read the newest one refuse to go back.
    market
        .run("verify trust before --before site")
        .refused("a client that read the publication before");
}

#[test]
fn a_failed_deployment_leaves_the_previous_generation() {
    let market = Market::published();
    // What the host serves; `site` is the record of the publishing job.
    market.copy("site", "live");
    let server = Server::start(&market.path("live"));
    let live = format!("http://{}", server.addr);
    market.generate_empty("empty");
    market.sign("empty", "site", "signed-two", "").success();
    market.publish("empty", "signed-two", "site").unwrap();
    assert_eq!(numbers(&market, "site"), (2, 2));

    // The deployment does not happen. The check of the host says so, and
    // clients go on with what is there.
    market
        .run(&format!("verify trust {live} --deployed site"))
        .refused("the host serves version 1 and not 2");
    let read = market.run(&format!("verify trust {live}")).success();
    assert!(read.starts_with("generation 1,"), "{read}");

    // The next run uses none of the numbers again.
    market.copy("site", "recorded");
    market.sign("one", "site", "signed-three", "").success();
    market.publish("one", "signed-three", "site").unwrap();
    assert_eq!(numbers(&market, "site"), (3, 3));
    for before in ["live", "recorded"] {
        let line = format!("verify trust site --before {before} --deployed site");
        market.run(&line).success();
    }
}

#[test]
fn the_offline_documents_are_renewed_without_new_keys() {
    let market = Market::published();
    market.copy("site", "before");
    let summary = market.next_root("offline", "", &[PASSPHRASE]).success();
    assert!(summary.contains("roots: 2\ntargets document: 2\n"));
    market.sign("one", "site", "signed", "").success();
    market.publish("one", "signed", "site").unwrap();
    // The catalog and its signer are the same, and so is the generation.
    assert_eq!(numbers(&market, "site"), (1, 2));
    market.run("verify trust site --before before").success();
    market
        .run("verify trust before")
        .refused("trust/2.root.json is missing on the site");
}

#[test]
fn a_replaced_signer_is_refused_and_its_key_never_comes_back() {
    let market = Market::published();
    market.copy("site", "before");
    market.new_signer_key("signer-2").success();
    let new = " --signer signer-2.pub";
    market.next_root("offline", new, &[PASSPHRASE]).success();

    market
        .sign("one", "site", "signed", "")
        .refused("but the newest root names the signer");
    let two = market.sign_with("signer-2", "one", "site", "signed", "");
    two.success();
    market.publish("one", "signed", "site").unwrap();
    // The new signer signs a generation of its own.
    assert_eq!(numbers(&market, "site"), (2, 2));
    market.run("verify trust site --before before").success();

    for used in ["signer.pub", "signer-2.pub"] {
        market
            .next_root("offline", &format!(" --signer {used}"), &[PASSPHRASE])
            .refused("was already used in a root");
    }
}

#[test]
fn the_offline_key_is_replaced_with_the_consent_of_the_old_one() {
    let market = Market::published();
    market.copy("site", "before");
    market
        .new_offline_key("offline-2", OTHER_PASSPHRASE)
        .success();
    let both = [PASSPHRASE, OTHER_PASSPHRASE];
    let new = " --new-key offline-2";
    // Not without the old one.
    market
        .next_root("offline-2", "", &[OTHER_PASSPHRASE])
        .refused("not the offline key of 1.root.json");
    market.next_root("offline", new, &both).success();
    let root = json(&market, "trust/2.root.json");
    assert_eq!(root["signatures"].as_array().unwrap().len(), 2);
    market.sign("one", "site", "signed", "").success();
    market.publish("one", "signed", "site").unwrap();
    market.run("verify trust site --before before").success();

    // From now on only the new one counts.
    market
        .next_root("offline", "", &[PASSPHRASE])
        .refused("not the offline key of 2.root.json");
    market
        .next_root("offline-2", "", &[OTHER_PASSPHRASE])
        .success();
    market
        .next_root(
            "offline-2",
            " --new-key offline",
            &[OTHER_PASSPHRASE, PASSPHRASE],
        )
        .refused("was already used in a root");
}

#[test]
fn documents_for_other_clients_are_refused() {
    let market = Market::published();
    // A chain that a tool for production could have made, and one of nobody.
    for (n, environment) in ["production", ""].iter().enumerate() {
        let authority = Authority::for_environment(environment).unwrap();
        let dir = market.path(&format!("foreign-{n}"));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("1.root.json"), authority.first_root()).unwrap();
        fs::copy(
            market.path("trust/1.targets.json"),
            dir.join("1.targets.json"),
        )
        .unwrap();
        let line = format!("check foreign-{n}");
        market.run(&line).refused("1.root.json: is not a test root");
    }
    // Another owner's documents: valid, but not for this site.
    let other = Market::published();
    let line = format!("verify trust {}", other.path("site").display());
    market
        .run(&line)
        .refused("trust/1.root.json is missing on the site, or is another");
}

#[test]
fn changed_offline_documents_are_refused() {
    let market = Market::with_root();
    market.next_root("offline", "", &[PASSPHRASE]).success();
    let check = |change: &dyn Fn(&Market), problem: &str| {
        let _ = fs::remove_dir_all(market.path("saved"));
        market.copy("trust", "saved");
        change(&market);
        market.run("check trust").refused(problem);
        fs::remove_dir_all(market.path("trust")).unwrap();
        market.copy("saved", "trust");
    };
    let edit = |file: &'static str, from: &'static str, to: &'static str| {
        move |market: &Market| {
            let text = market.text(file);
            assert!(text.contains(from), "{from}");
            fs::write(market.path(file), text.replacen(from, to, 1)).unwrap();
        }
    };
    check(
        &|m| fs::remove_file(m.path("trust/1.root.json")).unwrap(),
        "1.root.json: not found",
    );
    // A private key that somebody put there.
    check(
        &|m| fs::write(m.path("trust/signer"), m.text("signer")).unwrap(),
        "which is no root or targets document",
    );
    let version = "\"version\": 2";
    check(
        &edit("trust/2.root.json", version, "\"version\": 3"),
        "is version 3",
    );
    let paths = "\"catalog.json\"";
    check(
        &edit("trust/2.targets.json", paths, "\"*.json\""),
        "2.targets.json: ",
    );
    check(
        &edit(
            "trust/2.root.json",
            "\"consistent_snapshot\": true",
            "\"consistent_snapshot\": false",
        ),
        "consistent snapshots",
    );
    check(
        &edit(
            "trust/2.root.json",
            "\"expires\": \"20",
            "\"expires\": \"21",
        ),
        "2.root.json: ",
    );
    market.run("check trust").success();
    // A second first root would be a new start for clients.
    market
        .first_root("offline", "signer.pub", "365")
        .refused("is not empty");
}

#[test]
fn a_publication_that_clients_would_refuse_is_not_signed() {
    let market = Market::with_root();
    market.generate("one");
    market
        .run("sign one trust site signed --days 28 --first")
        .refused("DECKLY_SIGNING_KEY is empty: there is no key to sign with");
    market
        .sign("one", "site", "signed", "")
        .refused("Only the very first publication may say --first");
    let key = market.text("signer");
    for days in ["0", "30", "365"] {
        let line = format!("sign one trust site signed --days {days} --first");
        market
            .run_with(&line, "", Some(&key))
            .refused("a publication is current for 1 to 29 days");
    }
    assert!(!market.path("signed").exists());
    market.sign("one", "site", "signed", " --first").success();
    market.publish("one", "signed", "site").unwrap();

    market
        .sign("one", "site", "again", " --first")
        .refused("this is not the first publication");
    // The record of used numbers was lost in part.
    market.copy("site", "damaged");
    fs::remove_file(market.path("damaged/trust/timestamp.json")).unwrap();
    for more in ["", " --first"] {
        market
            .sign("one", "damaged", "again", more)
            .refused("Restore it: it is the record of used versions");
    }
    fs::write(market.path("one/catalog.json"), "{}").unwrap();
    market.sign("one", "site", "again", "").refused("not valid");
    assert!(!market.path("again").exists());

    for days in ["30", "2000"] {
        let empty = Market::new();
        empty.new_offline_key("offline", PASSPHRASE).success();
        empty.new_signer_key("signer").success();
        empty
            .first_root("offline", "signer.pub", days)
            .refused("valid for 60 to 1095 days");
        assert!(!empty.path("trust").exists());
    }
}

#[test]
fn a_site_with_a_missing_or_changed_file_is_refused() {
    let market = Market::published();
    for (folder, problem) in [("details", "not found"), ("media", "not found")] {
        market.copy("site", folder);
        let file = fs::read_dir(market.path(folder).join(folder));
        let file = file.unwrap().next().unwrap().unwrap().path();
        fs::remove_file(&file).unwrap();
        market
            .run(&format!("verify trust {folder}"))
            .refused(problem);
        fs::write(&file, "something else").unwrap();
        market
            .run(&format!("verify trust {folder}"))
            .refused("is not the approved file");
    }
    // An address that is not encrypted, or hides where it leads.
    for address in [
        "http://example.org/",
        "https://a@example.org/",
        "file:///etc/",
    ] {
        market
            .run(&format!("verify trust {address}"))
            .refused("is not a plain https address");
    }
}

/// The dates are what the owner decided, and the publishing job cannot
/// make its own documents outlast the offline ones.
#[test]
fn documents_expire_as_they_should() {
    let market = Market::published();
    let expires = |path: &str| -> jiff::Timestamp {
        let date = json(&market, path)["signed"]["expires"].clone();
        date.as_str().unwrap().parse().unwrap()
    };
    let days = |path: &str| {
        let hours = expires(path)
            .duration_since(jiff::Timestamp::now())
            .as_hours();
        (hours + 1) / 24
    };
    assert_eq!(days("site/trust/1.root.json"), 365);
    assert_eq!(days("site/trust/1.targets.json"), 365);
    assert_eq!(days("site/trust/timestamp.json"), 28);
    assert_eq!(days("site/trust/1.snapshot.json"), 28);
    for role in ["catalog-publisher", "revocations"] {
        assert_eq!(
            expires(&format!("site/trust/1.{role}.json")),
            expires("trust/1.targets.json")
        );
    }
}

#[test]
fn unknown_options_are_not_ignored() {
    let market = Market::published();
    for line in [
        "check trust --pined x",
        "sign one trust site signed --days 28 --frist x",
        "verify trust site --befor before",
        "verify trust site --before",
        "sign one trust site signed",
        "first-root trust --key offline --days 365",
        "sing",
        "",
    ] {
        market.run(line).refused("usage: deckly-sign");
    }
}
