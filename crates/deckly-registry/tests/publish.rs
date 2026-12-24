//! Publishing generated catalogs with signed documents to a host, and reading
//! them back over HTTP the way Deckly will: signed snapshot first, then
//! details and images checked against it.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod http;

use common::*;
use deckly_catalog::Offer;
use deckly_registry::publish::Publication;
use deckly_trust::testing::{Authority, Edition, Files};
use deckly_trust::{Store, TrustRoot};
use http::Server;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// A registry, the keys that sign its catalogs, and an empty host folder.
struct Setup {
    registry: Registry,
    authority: Authority,
    site: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let registry = Registry::fixture();
        let site = registry.out("site");
        fs::create_dir(&site).unwrap();
        Self {
            registry,
            authority: Authority::new().unwrap(),
            site,
        }
    }

    /// Generates the registry as it is now into the folder `name`.
    fn generate(&self, name: &str) -> PathBuf {
        self.registry.generate(name).success();
        self.registry.out(name)
    }

    fn sign(&self, generation: u64, generated: &Path) -> Files {
        self.sign_edition(&edition(generation, generated))
    }

    fn sign_edition(&self, edition: &Edition) -> Files {
        self.authority.publish(edition).unwrap()
    }

    fn prepare(&self, generated: &Path, signed: &Files) -> Result<Publication, Vec<String>> {
        Publication::prepare(generated, signed, &self.site)
    }

    #[track_caller]
    fn publish(&self, generated: &Path, signed: &Files) {
        self.prepare(generated, signed).unwrap().finish().unwrap();
    }

    #[track_caller]
    fn refused(&self, generated: &Path, signed: &Files, expected: &str) {
        let before = tree(&self.site);
        let problems = self.prepare(generated, signed).err().unwrap_or_default();
        assert!(
            problems.iter().any(|p| p.contains(expected)),
            "expected {expected:?}, got {problems:?}"
        );
        assert_eq!(tree(&self.site), before, "the host changed");
    }

    /// A second generation: changed details and a new screenshot.
    fn change(&self) {
        let media = self.registry.plugin(SKY).join("media");
        let mut png = fs::read(media.join("screenshot.png")).unwrap();
        png.extend_from_slice(b"another approved screenshot");
        fs::write(media.join("screenshot-2.png"), &png).unwrap();
        edit(&self.registry.release(SKY, "0.0.2"), |release| {
            release["changelog"] = "Adds Storm Radar, now with clouds.".into();
            let screenshot = &mut release["media"]["screenshots"][0];
            screenshot["file"] = "screenshot-2.png".into();
            screenshot["sha256"] = deckly_catalog::sha256(&png).into();
            screenshot["bytes"] = png.len().into();
        });
    }
}

fn edition(generation: u64, generated: &Path) -> Edition {
    let mut edition = Edition::new(
        generation,
        &fs::read(generated.join("catalog.json")).unwrap(),
    );
    edition.revocations = fs::read(generated.join("revocations.json")).unwrap();
    edition
}

/// A Deckly with its own state folder, which trusts the test root.
struct Reader {
    dir: TempDir,
    root: Vec<u8>,
}

/// What a reader saw of one generation.
#[derive(Debug, PartialEq)]
struct Read {
    generation: u64,
    catalog: Vec<u8>,
    /// Every details document and image, by path.
    files: BTreeMap<String, Vec<u8>>,
}

impl Reader {
    fn new(authority: &Authority) -> Self {
        Self {
            dir: TempDir::new().unwrap(),
            root: authority.first_root().to_vec(),
        }
    }

    /// Another Deckly that has seen what this one has.
    fn copy(&self) -> Self {
        let dir = TempDir::new().unwrap();
        common::copy(self.dir.path(), dir.path());
        Self {
            dir,
            root: self.root.clone(),
        }
    }

    /// Refreshes the signed snapshot, then loads the details and the images
    /// of every approved release, each checked against the signed catalog.
    fn read(&self, server: &Server) -> Result<Read, String> {
        let addr = server.addr;
        let store = Store::new(self.dir.path(), TrustRoot::test(&self.root).unwrap());
        let fresh = store.refresh(|path| http::get(addr, path))?;
        let snapshot = fresh.snapshot();
        let mut files = BTreeMap::new();
        let mut client = deckly_catalog::Client::new(|path: &str, max| {
            let bytes = http::fetch(addr, path, max)?;
            files.insert(path.to_string(), bytes.clone());
            Ok(bytes)
        });
        for listing in &snapshot.catalog().listings {
            for release in &listing.releases {
                let offer = Offer {
                    listing,
                    release,
                    package: &release.packages[0],
                };
                let details = client.details(&offer)?;
                client.image(&release.icon)?;
                for image in details.screenshots.iter().chain(&details.banner) {
                    client.image(image)?;
                }
            }
        }
        Ok(Read {
            generation: snapshot.generation(),
            catalog: snapshot.bytes().to_vec(),
            files,
        })
    }
}

fn write_tree(dir: &Path, files: &Files) {
    for (name, bytes) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

#[test]
fn a_published_snapshot_is_read_completely_over_http() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let signed = setup.registry.out("signed");
    write_tree(&signed, &setup.sign(1, &generated));

    let out = Command::new(env!("CARGO_BIN_EXE_deckly-registry"))
        .args([OsStr::new("publish"), generated.as_os_str()])
        .args([signed.as_os_str(), setup.site.as_os_str()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let server = Server::start(&setup.site);
    let read = Reader::new(&setup.authority).read(&server).unwrap();
    assert_eq!(read.generation, 1);
    assert_eq!(
        read.catalog,
        fs::read(generated.join("catalog.json")).unwrap()
    );
    // Every details document and image, exactly as generated.
    let mut expected = tree(&generated);
    expected.remove("catalog.json");
    expected.remove("revocations.json");
    assert_eq!(read.files, expected);
    assert!(read.files.keys().any(|p| p.starts_with("details/")));
    assert!(read.files.keys().any(|p| p.starts_with("media/")));
    // Only signed or content-addressed files are on the host: never the
    // unsigned index, which nothing could check.
    let published = tree(&setup.site);
    assert!(!published.contains_key("catalog.json"));
    assert!(!published.contains_key("revocations.json"));
    assert!(published.contains_key("trust/timestamp.json"));
    let requests = server.take_requests();
    assert!(requests.contains(&"/trust/timestamp.json".to_string()));
}

#[test]
fn uploads_follow_the_contract_order_and_end_with_the_timestamp() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let publication = setup
        .prepare(&generated, &setup.sign(1, &generated))
        .unwrap();
    let paths: Vec<_> = publication
        .uploads()
        .iter()
        .map(|u| u.path.as_str())
        .collect();
    let kind = |path: &str| match path {
        p if p.starts_with("media/") => 0,
        p if p.starts_with("details/") => 1,
        p if !p.starts_with("trust/") => {
            assert!(p.ends_with(".catalog.json") || p.ends_with(".revocations.json"));
            2
        }
        p if p.ends_with(".targets.json") => 3,
        "trust/1.catalog-publisher.json" | "trust/1.revocations.json" => 4,
        p if p.ends_with(".snapshot.json") => 5,
        p if p.ends_with(".root.json") => 6,
        "trust/timestamp.json" => 7,
        other => panic!("unexpected upload {other}"),
    };
    let kinds: Vec<_> = paths.iter().map(|p| kind(p)).collect();
    let mut sorted = kinds.clone();
    sorted.sort();
    assert_eq!(kinds, sorted, "{paths:?}");
    assert_eq!(paths.last(), Some(&"trust/timestamp.json"));
    assert_eq!(sorted.iter().filter(|k| **k == 7).count(), 1);
}

#[test]
fn an_interrupted_publish_leaves_the_previous_generation_readable() {
    let setup = Setup::new();
    let first = setup.generate("first");
    setup.publish(&first, &setup.sign(1, &first));
    let server = Server::start(&setup.site);
    let first_reader = Reader::new(&setup.authority);
    let previous = first_reader.read(&server).unwrap();
    assert_eq!(previous.generation, 1);
    let published = tree(&setup.site);

    setup.change();
    let second = setup.generate("second");
    let signed = setup.sign(2, &second);
    let steps = setup.prepare(&second, &signed).unwrap().uploads().len();
    assert!(steps >= 5, "{steps} uploads");

    // Stopped after each step: a client that had the last generation, and
    // one that starts now, both read all of it.
    for done in 0..steps {
        fs::remove_dir_all(&setup.site).unwrap();
        copy_tree(&published, &setup.site);
        let publication = setup.prepare(&second, &signed).unwrap();
        publication.stop_after(done).unwrap();
        let seen = first_reader.copy();
        assert_eq!(
            seen.read(&server).unwrap(),
            previous,
            "after {done} uploads"
        );
        let new = Reader::new(&setup.authority);
        assert_eq!(new.read(&server).unwrap(), previous, "after {done} uploads");

        // Running the same publication again completes it.
        setup.publish(&second, &signed);
        assert_eq!(seen.read(&server).unwrap().generation, 2);
        let read = Reader::new(&setup.authority).read(&server).unwrap();
        assert_eq!(read.generation, 2);
    }

    let read = first_reader.read(&server).unwrap();
    assert_eq!(read.generation, 2);
    assert_ne!(read.files, previous.files);
    // Clients that browse the saved first generation still find its files.
    for (path, bytes) in &previous.files {
        assert_eq!(fs::read(setup.site.join(path)).unwrap(), *bytes, "{path}");
    }
}

fn copy_tree(files: &BTreeMap<String, Vec<u8>>, dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    write_tree(dir, files);
}

#[test]
fn a_repeated_publication_uploads_nothing() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let signed = setup.sign(1, &generated);
    setup.publish(&generated, &signed);
    let before = tree(&setup.site);
    let again = setup.prepare(&generated, &signed).unwrap();
    assert!(again.uploads().is_empty(), "{:?}", again.uploads());
    again.finish().unwrap();
    assert_eq!(tree(&setup.site), before);
}

#[test]
fn a_missing_asset_is_refused_before_anything_is_uploaded() {
    for dir in ["details", "media"] {
        let setup = Setup::new();
        let generated = setup.generate("generated");
        let signed = setup.sign(1, &generated);
        let file = fs::read_dir(generated.join(dir))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::remove_file(&file).unwrap();
        let name = file.file_name().unwrap().to_str().unwrap();
        setup.refused(&generated, &signed, &format!("{dir}/{name}"));
        assert!(tree(&setup.site).is_empty());
    }
}

#[test]
fn a_missing_asset_on_the_host_is_an_explicit_error() {
    for dir in ["details", "media"] {
        let setup = Setup::new();
        let generated = setup.generate("generated");
        setup.publish(&generated, &setup.sign(1, &generated));
        let server = Server::start(&setup.site);
        for file in fs::read_dir(setup.site.join(dir)).unwrap() {
            fs::remove_file(file.unwrap().path()).unwrap();
        }
        let error = Reader::new(&setup.authority).read(&server).unwrap_err();
        assert!(
            error.contains(&format!("{dir}/")) && error.contains("not found"),
            "{error}"
        );
    }
}

/// Files with the right name and size but other content.
#[test]
fn substituted_details_and_media_are_refused() {
    for dir in ["details", "media"] {
        // On the host, after publishing: the reader refuses to use them.
        let setup = Setup::new();
        let generated = setup.generate("generated");
        let signed = setup.sign(1, &generated);
        setup.publish(&generated, &signed);
        let server = Server::start(&setup.site);
        let substituted = substitute(&setup.site.join(dir));
        let error = Reader::new(&setup.authority).read(&server).unwrap_err();
        assert!(error.contains("is not the approved file"), "{error}");
        // And the publisher does not paper over it.
        setup.refused(&generated, &signed, &substituted);

        // In the generated folder, before publishing: nothing is uploaded.
        let setup = Setup::new();
        let generated = setup.generate("generated");
        let signed = setup.sign(1, &generated);
        let substituted = substitute(&generated.join(dir));
        setup.refused(&generated, &signed, &substituted);
        assert!(tree(&setup.site).is_empty());
    }
}

/// Changes the last byte of each file in `dir`; returns one of the paths.
fn substitute(dir: &Path) -> String {
    let mut name = String::new();
    for file in fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        name = path.file_name().unwrap().to_str().unwrap().to_string();
    }
    format!("{}/{name}", dir.file_name().unwrap().to_str().unwrap())
}

#[test]
fn a_generation_number_is_never_reused_for_other_content() {
    let setup = Setup::new();
    let first = setup.generate("first");
    setup.publish(&first, &setup.sign(1, &first));
    let server = Server::start(&setup.site);
    let previous = Reader::new(&setup.authority).read(&server).unwrap();

    setup.change();
    let second = setup.generate("second");
    let mut reused = edition(1, &second);
    reused.revision = 2;
    setup.refused(&second, &setup.sign_edition(&reused), "generation 1");

    // Not even for the same catalog, issued again.
    let mut renewed = edition(1, &first);
    renewed.revision = 2;
    renewed.issued += std::time::Duration::from_secs(1);
    setup.refused(&first, &setup.sign_edition(&renewed), "generation 1");

    // Nor the publication number.
    let mut same_revision = edition(2, &second);
    same_revision.revision = 1;
    setup.refused(&second, &setup.sign_edition(&same_revision), "version 1");
    assert_eq!(
        Reader::new(&setup.authority).read(&server).unwrap(),
        previous
    );

    // A higher generation goes through, and after it no lower one.
    setup.publish(&second, &setup.sign(3, &second));
    let mut lower = edition(2, &first);
    lower.revision = 4;
    setup.refused(&first, &setup.sign_edition(&lower), "generation 2");
    assert_eq!(
        Reader::new(&setup.authority)
            .read(&server)
            .unwrap()
            .generation,
        3
    );
}

#[test]
fn a_renewal_keeps_the_generation_and_raises_the_version() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let first = edition(1, &generated);
    setup.publish(&generated, &setup.sign_edition(&first));
    let mut renewed = first.clone();
    renewed.revision = 2;
    renewed.expires += std::time::Duration::from_secs(60 * 60);
    let publication = setup
        .prepare(&generated, &setup.sign_edition(&renewed))
        .unwrap();
    let paths: Vec<_> = publication
        .uploads()
        .iter()
        .map(|u| u.path.as_str())
        .collect();
    assert_eq!(paths, ["trust/2.snapshot.json", "trust/timestamp.json"]);
    publication.finish().unwrap();
    let server = Server::start(&setup.site);
    assert_eq!(
        Reader::new(&setup.authority)
            .read(&server)
            .unwrap()
            .generation,
        1
    );
}

#[test]
fn signed_documents_must_belong_to_the_generated_catalog() {
    let setup = Setup::new();
    let first = setup.generate("first");
    setup.change();
    let second = setup.generate("second");
    setup.refused(&second, &setup.sign(1, &first), "not the generated catalog");

    // Each document is authentic, but they are from two publications.
    let mut mixed = setup.sign(2, &second);
    let other = setup.sign(3, &second);
    mixed.insert(
        "trust/timestamp.json".into(),
        other["trust/timestamp.json"].clone(),
    );
    setup.refused(&second, &mixed, "trust/3.snapshot.json");

    let mut extra = setup.sign(1, &second);
    extra.insert("trust/notes.txt".into(), b"hello".to_vec());
    setup.refused(&second, &extra, "trust/notes.txt");

    let mut unsigned = setup.sign(1, &second);
    unsigned.insert(
        "catalog.json".into(),
        fs::read(second.join("catalog.json")).unwrap(),
    );
    setup.refused(&second, &unsigned, "catalog.json: is not");

    // The generated folder holds the catalog and its files, nothing else.
    fs::write(second.join("media/extra.png"), b"x").unwrap();
    setup.refused(&second, &setup.sign(1, &second), "media/extra.png");
}

/// Generation 1 published, a reader that has it, and generation 2 generated.
fn started() -> (Setup, PathBuf, PathBuf, Server, Reader) {
    let setup = Setup::new();
    let first = setup.generate("first");
    setup.publish(&first, &setup.sign(1, &first));
    let server = Server::start(&setup.site);
    let reader = Reader::new(&setup.authority);
    assert_eq!(reader.read(&server).unwrap().generation, 1);
    setup.change();
    let second = setup.generate("second");
    (setup, first, second, server, reader)
}

/// Both a reader that had generation 1 and a new one still read it.
#[track_caller]
fn still_first(setup: &Setup, server: &Server, reader: &Reader) {
    assert_eq!(reader.copy().read(server).unwrap().generation, 1);
    let new = Reader::new(&setup.authority);
    assert_eq!(new.read(server).unwrap().generation, 1);
}

/// Clients ask for the next root before anything else: a wrong one would
/// stop them all, and could never be corrected.
#[test]
fn a_root_that_does_not_follow_is_refused() {
    let (mut setup, _, second, server, reader) = started();
    let signed = setup.sign(2, &second);
    let mut garbage = signed.clone();
    garbage.insert("trust/2.root.json".into(), b"hello".to_vec());
    setup.refused(&second, &garbage, "trust/2.root.json is not valid");

    let mut copied = signed.clone();
    let first_root = signed["trust/1.root.json"].clone();
    copied.insert("trust/2.root.json".into(), first_root);
    setup.refused(&second, &copied, "trust/2.root.json is version 1");

    let mut other = setup.authority.clone();
    other.environment = "production".into();
    other.issue_root().unwrap();
    let elsewhere = other.publish(&edition(2, &second)).unwrap();
    setup.refused(&second, &elsewhere, "trust/2.root.json is for production");
    still_first(&setup, &server, &reader);

    // The right one is still possible.
    setup.authority.issue_root().unwrap();
    setup.publish(&second, &setup.sign(2, &second));
    assert_eq!(reader.read(&server).unwrap().generation, 2);
}

#[test]
fn an_oversized_root_is_refused() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let mut signed = setup.sign(1, &generated);
    let root = signed.get_mut("trust/1.root.json").unwrap();
    root.extend(vec![b' '; 70_000]);
    setup.refused(&generated, &signed, "larger than 65536 bytes");
}

/// What no client would accept must not replace what they read now.
#[test]
fn a_publication_that_clients_would_refuse_is_not_published() {
    let (mut setup, _, second, server, reader) = started();

    // Signed by a key that the root does not know.
    let mut thief = setup.authority.clone();
    thief.timestamp = Some(deckly_trust::testing::TestKey::new().unwrap());
    let forged = thief.publish(&edition(2, &second)).unwrap();
    setup.refused(&second, &forged, "timestamp");

    // Expired, as when an old run is repeated late.
    let mut late = edition(2, &second);
    late.issued -= std::time::Duration::from_secs(2 * 60 * 60);
    late.expires = late.issued + std::time::Duration::from_secs(60 * 60);
    setup.refused(&second, &setup.sign_edition(&late), "expired");

    still_first(&setup, &server, &reader);

    // Nothing was used up: the correct files get the same numbers.
    setup.authority.timestamp = None;
    setup.publish(&second, &setup.sign(2, &second));
    assert_eq!(reader.read(&server).unwrap().generation, 2);
}

/// A timestamp that leads back to an older snapshot.
#[test]
fn a_snapshot_version_never_goes_down() {
    let (setup, _, second, server, reader) = started();
    setup.publish(&second, &setup.sign(2, &second));

    let mut older = setup.authority.clone();
    older.snapshot_version = Some(1);
    let rolled_back = older.publish(&edition(3, &second)).unwrap();
    setup.refused(&second, &rolled_back, "snapshot version 1 is lower");
    assert_eq!(reader.read(&server).unwrap().generation, 2);
}

/// TUF clients refuse a snapshot that drops a role they saw.
#[test]
fn a_role_is_never_dropped() {
    let mut setup = Setup::new();
    setup.authority.other_roles = vec![("extra".into(), Vec::new())];
    let first = setup.generate("first");
    setup.publish(&first, &setup.sign(1, &first));
    let server = Server::start(&setup.site);
    let reader = Reader::new(&setup.authority);
    reader.read(&server).unwrap();

    setup.change();
    let second = setup.generate("second");
    setup.authority.other_roles.clear();
    setup.authority.issue_root().unwrap();
    let signed = setup.sign(2, &second);
    setup.refused(&second, &signed, "extra");
    still_first(&setup, &server, &reader);
}

/// When the new root replaces the timestamp key, the old timestamp stops
/// verifying. Roots go up directly before the timestamp, so that is the
/// only step after which nothing can be read.
#[test]
fn a_key_change_leaves_one_gap_between_root_and_timestamp() {
    let (mut setup, _, second, server, reader) = started();
    setup.authority.publisher = deckly_trust::testing::TestKey::new().unwrap();
    setup.authority.issue_root().unwrap();
    let signed = setup.sign(2, &second);
    let published = tree(&setup.site);
    let paths: Vec<_> = setup
        .prepare(&second, &signed)
        .unwrap()
        .uploads()
        .iter()
        .map(|u| u.path.clone())
        .collect();
    let root = paths.iter().position(|p| p == "trust/2.root.json").unwrap();
    assert_eq!(paths[root + 1], "trust/timestamp.json", "{paths:?}");

    let mut gaps = Vec::new();
    for done in 0..paths.len() {
        fs::remove_dir_all(&setup.site).unwrap();
        copy_tree(&published, &setup.site);
        setup
            .prepare(&second, &signed)
            .unwrap()
            .stop_after(done)
            .unwrap();
        let seen = reader.copy();
        match seen.read(&server) {
            Ok(read) => assert_eq!(read.generation, 1, "after {done}"),
            Err(e) => {
                assert!(e.contains("timestamp"), "{e}");
                // A client that had a catalog keeps it.
                let store = Store::new(seen.dir.path(), TrustRoot::test(&seen.root).unwrap());
                assert_eq!(store.cached().unwrap().unwrap().generation(), 1);
                gaps.push(done);
            }
        }
        let new = Reader::new(&setup.authority).read(&server);
        assert_eq!(new.is_err(), gaps.last() == Some(&done), "after {done}");
    }
    assert_eq!(gaps, [root + 1]);
    setup.publish(&second, &signed);
    assert_eq!(reader.read(&server).unwrap().generation, 2);
}

#[test]
fn only_one_publication_runs_at_a_time() {
    let (setup, _, second, _server, _reader) = started();
    let running = setup.prepare(&second, &setup.sign(2, &second)).unwrap();
    let problems = setup.prepare(&second, &setup.sign(3, &second)).unwrap_err();
    assert!(
        problems.iter().any(|p| p.contains("another publication")),
        "{problems:?}"
    );
    running.finish().unwrap();
    setup.publish(&second, &setup.sign(3, &second));
}

/// Another tool replaced the timestamp after the checks: an older one is
/// never put back.
#[test]
fn a_timestamp_replaced_meanwhile_is_kept() {
    let (setup, _, second, _server, _reader) = started();
    let slow = setup.prepare(&second, &setup.sign(2, &second)).unwrap();
    let newer = setup.sign(3, &second);
    write_tree(&setup.site, &newer);
    let error = slow.finish().unwrap_err();
    assert!(error.contains("trust/timestamp.json"), "{error}");
    assert_eq!(
        fs::read(setup.site.join("trust/timestamp.json")).unwrap(),
        newer["trust/timestamp.json"]
    );
}

/// Only "not found" means that the host has no such file.
#[cfg(unix)]
#[test]
fn a_host_that_cannot_be_read_is_not_taken_as_empty() {
    use std::os::unix::fs::PermissionsExt;
    let (setup, first, second, _server, _reader) = started();
    setup.publish(&second, &setup.sign(2, &second));
    let trust = setup.site.join("trust");
    fs::set_permissions(&trust, fs::Permissions::from_mode(0o000)).unwrap();
    let blocked = fs::metadata(trust.join("timestamp.json")).is_err();
    let result = setup.prepare(&first, &setup.sign(1, &first));
    fs::set_permissions(&trust, fs::Permissions::from_mode(0o755)).unwrap();
    if !blocked {
        return; // Running with rights that ignore permissions.
    }
    let problems = result.unwrap_err();
    assert!(
        problems.iter().any(|p| p.contains("ermission denied")),
        "{problems:?}"
    );
}

#[cfg(unix)]
#[test]
fn linked_folders_on_the_host_are_refused() {
    for dir in ["media", "details", "trust"] {
        let setup = Setup::new();
        let generated = setup.generate("generated");
        let outside = setup.registry.out("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, setup.site.join(dir)).unwrap();
        setup.refused(&generated, &setup.sign(1, &generated), dir);
        assert!(tree(&outside).is_empty(), "{dir}");
    }
}

/// A link that appears after the checks is refused all the same.
#[cfg(unix)]
#[test]
fn a_folder_linked_after_the_checks_is_not_written_through() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let publication = setup
        .prepare(&generated, &setup.sign(1, &generated))
        .unwrap();
    let outside = setup.registry.out("outside");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, setup.site.join("media")).unwrap();
    let error = publication.finish().unwrap_err();
    assert!(error.contains("media/"), "{error}");
    assert!(tree(&outside).is_empty());
}

/// A changed generated folder: details that name a screenshot larger than
/// the format allows. Clients would refuse those details.
#[test]
fn details_beyond_the_format_limits_are_refused() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let path = generated.join("catalog.json");
    let mut catalog: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let release = &mut catalog["listings"][2]["releases"][0];
    let old = generated.join(format!(
        "details/{}.json",
        release["details"]["sha256"].as_str().unwrap()
    ));
    let mut details: serde_json::Value = serde_json::from_slice(&fs::read(&old).unwrap()).unwrap();
    let shot = &mut details["screenshots"][0];
    let png_path = generated.join(format!("media/{}.png", shot["sha256"].as_str().unwrap()));
    let mut png = fs::read(&png_path).unwrap();
    png.resize(3_000_001, 0);
    let hash = deckly_catalog::sha256(&png);
    fs::write(generated.join(format!("media/{hash}.png")), &png).unwrap();
    shot["sha256"] = hash.into();
    shot["bytes"] = png.len().into();
    let bytes = serde_json::to_vec(&details).unwrap();
    fs::remove_file(&old).unwrap();
    let hash = deckly_catalog::sha256(&bytes);
    fs::write(generated.join(format!("details/{hash}.json")), &bytes).unwrap();
    release["details"]["sha256"] = hash.into();
    release["details"]["bytes"] = bytes.len().into();
    fs::write(&path, serde_json::to_vec(&catalog).unwrap()).unwrap();
    let signed = setup.sign(1, &generated);
    setup.refused(
        &generated,
        &signed,
        "a screenshot is larger than 3000000 bytes",
    );
}

/// Changes the keys and the edition of the next publication.
type Change = fn(&mut Authority, &mut Edition);

/// Ways that Deckly's client refuses a publication, and some it accepts:
/// (what, a first publication, clients accept it, the change).
fn client_cases() -> Vec<(&'static str, bool, bool, Change)> {
    use deckly_trust::testing::TestKey;
    use std::time::Duration;
    const HOUR: Duration = Duration::from_secs(60 * 60);
    fn roles(n: usize) -> Vec<(String, Vec<String>)> {
        (0..n).map(|i| (format!("role-{i}"), Vec::new())).collect()
    }
    vec![
        ("the next generation", false, true, |_, _| {}),
        ("a first publication", true, true, |_, _| {}),
        ("16 documents", false, true, |a, _| {
            a.other_roles = roles(11);
            a.issue_root().unwrap();
        }),
        ("17 documents", false, false, |a, _| {
            a.other_roles = roles(12);
            a.issue_root().unwrap();
        }),
        ("an unknown timestamp key", false, false, |a, _| {
            a.timestamp = Some(TestKey::new().unwrap());
        }),
        ("expired", false, false, |_, e| {
            e.issued -= 2 * HOUR;
            e.expires = e.issued + HOUR;
        }),
        ("current for 29 days", false, true, |_, e| {
            e.expires = e.issued + 29 * 24 * HOUR;
        }),
        ("current for 31 days", false, false, |_, e| {
            e.expires = e.issued + 31 * 24 * HOUR;
        }),
        ("issued an hour ahead", false, false, |_, e| {
            e.issued += HOUR
        }),
        ("issued five minutes ahead", false, true, |_, e| {
            e.issued += HOUR / 12;
        }),
        (
            "a root without consistent snapshots",
            false,
            false,
            |a, _| {
                a.inconsistent = true;
                a.issue_root().unwrap();
                a.inconsistent = false;
                a.issue_root().unwrap();
            },
        ),
        ("nobody signs revocations", true, false, |a, _| {
            a.revocation_paths.clear();
        }),
        (
            "a signer of revocations and catalogs",
            true,
            false,
            |a, _| {
                a.revocation_paths.push("catalog.json".into());
            },
        ),
        ("roots for no environment", true, false, |a, _| {
            *a = Authority::for_environment("").unwrap();
        }),
        ("roots for staging", true, false, |a, _| {
            *a = Authority::for_environment("staging").unwrap();
        }),
    ]
}

/// `publish` refuses to take a revocation back, as clients do.
#[test]
fn a_published_revocation_stays() {
    let revoked = |package: &str| {
        serde_json::json!({
            "id": "com.example.gone", "version": "0.0.1", "packages": [package.repeat(64)],
            "reason": "Made up.", "since": "2026-02-01T10:00:00Z"
        })
    };
    let (setup, _, second, server, reader) = started();
    let publish = |generation: u64, list: &[serde_json::Value]| {
        let text = serde_json::json!({"format": 1, "revocations": list}).to_string();
        fs::write(second.join("revocations.json"), text).unwrap();
        setup.sign(generation, &second)
    };
    let signed = publish(2, &[revoked("8")]);
    setup.publish(&second, &signed);
    assert_eq!(reader.read(&server).unwrap().generation, 2);

    for list in [&[][..], &[revoked("9")]] {
        let signed = publish(3, list);
        let missing = "the revocation of com.example.gone 0.0.1 is missing";
        setup.refused(&second, &signed, missing);
        let clients = clients_read(&setup, &signed, Some(&reader)).unwrap_err();
        assert!(clients.contains(missing), "{clients}");
    }

    // A signed file that is not the generated one, and a catalog that still
    // offers what is revoked.
    let other = publish(3, &[revoked("8")]);
    let signed = publish(3, &[revoked("8"), revoked("9")]);
    setup.refused(&second, &other, "is not the generated revocations.json");
    setup.publish(&second, &signed);
    let catalog = fs::read(second.join("catalog.json")).unwrap();
    let catalog = deckly_catalog::Catalog::parse(&catalog).unwrap();
    let mut listed = revoked("8");
    listed["packages"][0] = catalog.listings[2].releases[0].packages[0]
        .sha256
        .clone()
        .into();
    let signed = publish(4, &[listed]);
    setup.refused(&second, &signed, "com.example.sky 0.0.2 is revoked");
}

/// What a client that read the host, and a new one, say about the host with
/// `signed` added: the generation that both read, or the first refusal.
fn clients_read(setup: &Setup, signed: &Files, reader: Option<&Reader>) -> Result<u64, String> {
    let host = TempDir::new().unwrap();
    write_tree(host.path(), &tree(&setup.site));
    write_tree(host.path(), signed);
    let refresh = |dir: &Path, root: &[u8]| {
        let store = Store::new(dir, TrustRoot::test(root)?);
        let fresh = store.refresh(|path| {
            Ok::<_, String>(
                fs::read(host.path().join(path))
                    .ok()
                    .map(std::io::Cursor::new),
            )
        })?;
        Ok::<_, String>(fresh.snapshot().generation())
    };
    if let Some(reader) = reader {
        let seen = reader.copy();
        refresh(seen.dir.path(), &seen.root)?;
    }
    let new = TempDir::new().unwrap();
    refresh(new.path(), setup.authority.first_root())
}

/// Publisher and client must not drift apart: what clients refuse is never
/// published, and what they accept is.
#[test]
fn publish_refuses_what_clients_refuse() {
    for (what, first, accepted, change) in client_cases() {
        let (mut setup, generated, reader) = if first {
            let setup = Setup::new();
            let generated = setup.generate("first");
            (setup, generated, None)
        } else {
            let (setup, _, second, _server, reader) = started();
            (setup, second, Some(reader))
        };
        let mut next = edition(if first { 1 } else { 2 }, &generated);
        change(&mut setup.authority, &mut next);
        let signed = setup.authority.publish(&next).unwrap();

        let clients = clients_read(&setup, &signed, reader.as_ref());
        assert_eq!(clients.is_ok(), accepted, "{what}: clients say {clients:?}");
        let published = setup.prepare(&generated, &signed).map(drop);
        assert_eq!(
            published.is_ok(),
            accepted,
            "{what}: clients say {clients:?}, publish says {published:?}"
        );
    }
}

/// The same publication puts back what the host lost, and only that.
#[test]
fn a_host_that_lost_a_document_is_repaired_by_publishing_again() {
    let changed = "a published file never changes";
    for (lost, refusal) in [
        ("trust/1.targets.json", changed),
        (
            "trust/1.catalog-publisher.json",
            "generation 1 was already published with other content",
        ),
        ("trust/1.snapshot.json", changed),
    ] {
        let setup = Setup::new();
        let first = setup.generate("first");
        let signed = setup.sign(1, &first);
        setup.publish(&first, &signed);
        let server = Server::start(&setup.site);

        fs::remove_file(setup.site.join(lost)).unwrap();
        assert!(Reader::new(&setup.authority).read(&server).is_err());
        setup.change();
        let second = setup.generate("second");
        setup.refused(
            &second,
            &setup.sign(2, &second),
            "publish the current publication again",
        );
        setup.publish(&first, &signed);
        let read = Reader::new(&setup.authority).read(&server).unwrap();
        assert_eq!(read.generation, 1, "{lost}");

        // Other content is still refused.
        let mut bytes = fs::read(setup.site.join(lost)).unwrap();
        bytes.push(b'\n');
        fs::write(setup.site.join(lost), bytes).unwrap();
        setup.refused(&first, &signed, refusal);
    }
}

#[test]
fn a_new_site_is_created_with_its_parents() {
    let mut setup = Setup::new();
    let generated = setup.generate("generated");
    setup.site = setup.registry.out("www/market/site");
    setup.publish(&generated, &setup.sign(1, &generated));
    let server = Server::start(&setup.site);
    Reader::new(&setup.authority).read(&server).unwrap();
}

#[test]
fn the_current_folder_can_be_the_site() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let signed = setup.registry.out("signed");
    write_tree(&signed, &setup.sign(1, &generated));
    let out = Command::new(env!("CARGO_BIN_EXE_deckly-registry"))
        .current_dir(&setup.site)
        .args([OsStr::new("publish"), generated.as_os_str()])
        .args([signed.as_os_str(), OsStr::new(".")])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let server = Server::start(&setup.site);
    Reader::new(&setup.authority).read(&server).unwrap();
}

#[cfg(unix)]
#[test]
fn a_linked_partial_file_is_not_written_through() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    let publication = setup
        .prepare(&generated, &setup.sign(1, &generated))
        .unwrap();
    let outside = setup.registry.out("outside.txt");
    fs::write(&outside, "mine").unwrap();
    fs::create_dir(setup.site.join("trust")).unwrap();
    let partial = format!("trust/.timestamp.json.{}.partial", std::process::id());
    std::os::unix::fs::symlink(&outside, setup.site.join(partial)).unwrap();
    publication.finish().unwrap();
    assert_eq!(fs::read_to_string(&outside).unwrap(), "mine");
}

/// What a killed run left is removed, so that it is never deployed.
#[test]
fn partial_files_of_a_stopped_run_are_removed() {
    let setup = Setup::new();
    let generated = setup.generate("generated");
    for dir in ["", "trust/", "details/", "media/"] {
        fs::create_dir_all(setup.site.join(dir)).unwrap();
        fs::write(setup.site.join(format!("{dir}.x.json.1.partial")), "x").unwrap();
    }
    setup.publish(&generated, &setup.sign(1, &generated));
    let left: Vec<_> = tree(&setup.site)
        .into_keys()
        .filter(|path| path.ends_with(".partial"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
