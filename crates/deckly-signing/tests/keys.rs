//! Private keys stay private.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use std::fs;

/// The base64 lines of a key file.
fn secret_lines(text: &str) -> Vec<&str> {
    let lines = text.lines().skip(1).filter(|line| !line.starts_with("--"));
    lines.collect()
}

#[test]
fn keys_are_never_printed_and_the_public_half_has_nothing_of_them() {
    let market = Market::new();
    let runs = [
        ("offline", market.new_offline_key("offline", PASSPHRASE)),
        ("signer", market.new_signer_key("signer")),
    ];
    for (file, run) in runs {
        let printed = format!("{}{}", run.stdout, run.stderr);
        run.success();
        let (private, public) = (market.text(file), market.text(&format!("{file}.pub")));
        assert!(!secret_lines(&private).is_empty());
        for line in secret_lines(&private) {
            assert!(!printed.contains(line) && !public.contains(line));
        }
        assert!(!printed.contains(PASSPHRASE) && !private.contains(PASSPHRASE));
        assert!(printed.contains("key ID: "));
    }
    assert!(
        market
            .text("offline")
            .contains("BEGIN ENCRYPTED PRIVATE KEY")
    );
    // Two keys are two keys.
    market.new_signer_key("second").success();
    assert_ne!(market.text("signer.pub"), market.text("second.pub"));
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_a_key() {
    use std::os::unix::fs::PermissionsExt;

    let market = Market::with_root();
    for file in ["offline", "signer"] {
        let mode = fs::metadata(market.path(file))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{file}");
    }
    // A copy that others can read is not used.
    let readable = fs::Permissions::from_mode(0o644);
    fs::set_permissions(market.path("offline"), readable.clone()).unwrap();
    market
        .next_root("offline", "", &[PASSPHRASE])
        .refused("others can read it");
    fs::set_permissions(market.path("signer"), readable).unwrap();
    market.generate_empty("empty");
    market
        .run("sign empty trust site signed --days 28 --first --key signer")
        .refused("others can read it");
}

#[test]
fn an_existing_file_is_never_replaced() {
    let market = Market::new();
    market.new_signer_key("signer").success();
    let before = (market.text("signer"), market.text("signer.pub"));
    market.new_signer_key("signer").refused("already exists");
    market
        .new_offline_key("signer", PASSPHRASE)
        .refused("already exists");
    assert_eq!(before, (market.text("signer"), market.text("signer.pub")));

    // A public half alone is enough, and no key is left without one.
    fs::write(market.path("other.pub"), "kept").unwrap();
    market.new_signer_key("other").refused("already exists");
    assert!(!market.path("other").exists());
    assert_eq!(market.text("other.pub"), "kept");

    // A link does not lead the key somewhere else.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(market.path("elsewhere"), market.path("link")).unwrap();
        market.new_signer_key("link").refused("already exists");
        assert!(!market.path("elsewhere").exists());
    }
}

#[test]
fn a_key_never_goes_into_a_git_checkout() {
    let market = Market::new();
    // A checkout, a worktree, whose `.git` is a file, and a bare repository.
    fs::create_dir_all(market.path("checkout/.git")).unwrap();
    fs::create_dir_all(market.path("checkout/deep/er")).unwrap();
    fs::create_dir(market.path("worktree")).unwrap();
    fs::write(market.path("worktree/.git"), "gitdir: elsewhere").unwrap();
    fs::create_dir_all(market.path("bare/objects")).unwrap();
    fs::write(market.path("bare/HEAD"), "ref: refs/heads/main").unwrap();
    let mut places = vec![
        "checkout",
        "checkout/.git",
        "checkout/deep/er",
        "worktree",
        "bare",
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(market.path("checkout/deep"), market.path("link")).unwrap();
        places.push("link");
    }
    for place in places {
        let file = format!("{place}/key");
        market.new_signer_key(&file).refused("git repository");
        market
            .new_offline_key(&file, PASSPHRASE)
            .refused("git repository");
        assert!(!market.path(&file).exists(), "{place}");
        assert!(!market.path(&format!("{file}.pub")).exists(), "{place}");
    }
    // One that was moved there is not used either.
    market.new_offline_key("offline", PASSPHRASE).success();
    market.new_signer_key("signer").success();
    fs::rename(market.path("offline"), market.path("checkout/offline")).unwrap();
    market
        .first_root("checkout/offline", "signer.pub", "365")
        .refused("git repository");
}

#[test]
fn the_offline_key_needs_its_passphrase() {
    let market = Market::new();
    market
        .new_offline_key("offline", "too short")
        .refused("at least 16 characters");
    market.new_offline_key("offline", "").refused("at least 16");
    assert!(!market.path("offline").exists());

    market.new_offline_key("offline", PASSPHRASE).success();
    market.new_signer_key("signer").success();
    let line = "first-root trust --key offline --signer signer.pub --days 365";
    for wrong in ["", "\n", "not the passphrase\n"] {
        market
            .run_with(line, wrong, None)
            .refused("the passphrase is wrong");
    }
    assert!(!market.path("trust").exists());
}

#[test]
fn keys_do_not_stand_in_for_each_other() {
    let market = Market::with_root();
    // The offline key is never what the publishing job signs with.
    market.generate_empty("empty");
    market
        .sign_with("offline", "empty", "site", "signed", " --first")
        .refused("DECKLY_SIGNING_KEY: is not a test signer key");
    // The signer's key signs no root, and its place takes no offline key.
    market.new_signer_key("signer-2").success();
    market
        .next_root("signer", "", &[PASSPHRASE])
        .refused("is not a test offline key");
    market
        .next_root("offline", " --signer offline.pub", &[PASSPHRASE])
        .refused("is not a signer's key");
    // The private half is not taken for the public one, and is not shown.
    let run = market.next_root("offline", " --signer signer-2", &[PASSPHRASE]);
    let private = market.text("signer-2");
    for line in secret_lines(&private) {
        assert!(!run.stderr.contains(line));
    }
    run.refused("is not the .pub file");

    // Nor when somebody puts it on the command line, in any place.
    for option in ["--key", "--signer", "--what"] {
        let line = format!("sign empty trust site signed --days 28 {option} ");
        let args = line.trim_end().split(' ').chain([private.as_str()]);
        let run = market.run_args(args, "", None);
        for line in secret_lines(&private) {
            assert!(!run.stderr.contains(line));
        }
        run.refused("a key never goes on the command line");
    }

    // Damaged keys are refused without a word about their content.
    let damaged = private.replace("BEGIN PRIVATE KEY-----\nM", "BEGIN PRIVATE KEY-----\nN");
    assert_ne!(damaged, private);
    let sign = "sign empty trust site signed --days 28 --first";
    for text in [&damaged, "nonsense", "nonsense\nnonsense"] {
        let run = market.run_with(sign, "", Some(text));
        for line in text.lines().filter(|l| !l.starts_with("--")) {
            assert!(!run.stderr.contains(line), "{}", run.stderr);
        }
        run.refused("DECKLY_SIGNING_KEY: is");
    }
}

#[test]
fn production_keys_are_refused_by_a_tool_for_tests() {
    let market = Market::with_root();
    for file in ["offline", "signer", "signer.pub"] {
        let text = market
            .text(file)
            .replace("Marketplace test", "Marketplace production")
            .replace(
                "\"environment\": \"test\"",
                "\"environment\": \"production\"",
            );
        assert_ne!(text, market.text(file));
        fs::write(market.path(file), text).unwrap();
    }
    market
        .next_root("offline", "", &[PASSPHRASE])
        .refused("is not a test offline key");
    market
        .first_root("offline", "signer.pub", "365")
        .refused("signer.pub: is not a test key");
    market.generate_empty("empty");
    market
        .sign("empty", "site", "signed", " --first")
        .refused("is not a test signer key");
}
