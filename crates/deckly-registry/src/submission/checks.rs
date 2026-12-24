//! The checks of one candidate whose record the registry can read.

use super::dependencies::{self, Crates, Dependencies};
use super::github::{Asset, GitHub};
use super::outside::{Failure, Outside};
use super::report::{self, Change, Check, Facts, Report};
use super::{Policy, archive};
use crate::image;
use crate::record::{self, Review};
use deckly_catalog::Badge;
use deckly_plugin_protocol::{Manifest, PROTOCOL};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::Path;

pub struct Checker<'a> {
    pub report: Report,
    pub facts: Facts,
    pub outside: &'a dyn Outside,
    pub policy: &'a Policy,
    /// Who pushed the pull request's commit.
    pub pushed_by: Option<u64>,
    pub plugin: &'a record::Plugin,
    pub release: &'a record::Release,
    /// The last published release.
    pub last: Option<&'a record::Release>,
}

fn targets(release: &record::Release) -> BTreeMap<&str, BTreeSet<deckly_catalog::Session>> {
    let targets = release.packages.iter().flat_map(|p| &p.targets);
    targets
        .map(|t| (t.target.as_str(), t.sessions.iter().copied().collect()))
        .collect()
}

/// How an entry changed since the last published release.
fn change<T: PartialEq>(first: bool, old: Option<&T>, new: &T) -> Change {
    match old {
        _ if first => Change::First,
        None => Change::Added,
        Some(old) if old == new => Change::Same,
        Some(_) => Change::Changed,
    }
}

impl<'a> Checker<'a> {
    fn github(&self) -> GitHub<'a> {
        let url = &self.plugin.repository;
        GitHub {
            outside: self.outside,
            name: url.strip_prefix("https://github.com/").unwrap_or(url),
        }
    }

    /// The answer, or a blocker that says why there is none.
    fn answer<T>(&mut self, check: Check, what: &str, answer: Result<T, Failure>) -> Option<T> {
        match answer {
            Ok(answer) => Some(answer),
            Err(Failure::Missing) => {
                // That is an answer too.
                self.report.finished(check);
                self.report
                    .block(check, format!("{what} does not exist, or is not public"));
                None
            }
            Err(Failure::NotRun(e)) => {
                self.report
                    .block(check, format!("could not check {what}: {e}"));
                None
            }
        }
    }

    pub fn close(self) -> Report {
        let mut report = self.report;
        report.facts = Some(self.facts);
        report.close()
    }

    /// What the record says, and whether this version may still be proposed.
    pub fn record(&mut self, releases: &[record::Release]) {
        let release = self.release;
        let facts = &mut self.facts;
        facts.name = release.name.clone();
        facts.summary = release.summary.clone();
        facts.publisher = self.plugin.publisher.id.clone();
        facts.publisher_name = self.plugin.publisher.name.clone();
        facts.repository = self.plugin.repository.clone();
        facts.revision = release.source.revision.clone();
        facts.previous = self
            .last
            .map(|r| (r.version.to_string(), r.source.revision.clone()));
        facts.license = release.license.clone();
        facts.deckly = match &release.deckly.below {
            Some(below) => format!("{} up to, not including, {below}", release.deckly.min),
            None => format!("{} or newer", release.deckly.min),
        };
        facts.protocol = release.protocol;

        let report = &mut self.report;
        if release.review != Review::Pending {
            report.block(
                Check::Record,
                "a submission has \"review\": \"pending\"; only a maintainer records a decision",
            );
        }
        let earlier = releases.iter().find(|r| r.version == release.version);
        if earlier.is_some_and(|r| r.review != Review::Pending) {
            report.block(
                Check::Record,
                "this version was already decided; submit a new version",
            );
        }
        if let Some(last) = self.last {
            if release.version < last.version {
                report.warn(
                    Check::Record,
                    format!(
                        "the version is lower than the published {}, so most users will not be \
                         offered it",
                        last.version
                    ),
                );
            }
            for (what, old, new) in [
                ("name", &last.name, &release.name),
                ("license", &last.license, &release.license),
            ] {
                if old != new {
                    report.warn(
                        Check::Record,
                        format!("the {what} was {old:?} and is now {new:?}"),
                    );
                }
            }
        }
        report.finished(Check::Record);

        let first = self.last.is_none();
        let old = self.last.map(targets).unwrap_or_default();
        let new = targets(release);
        for (target, sessions) in &new {
            self.facts.targets.push(report::Target {
                target: (*target).into(),
                sessions: sessions.iter().copied().collect(),
                change: change(first, old.get(target), sessions),
            });
        }
        for (target, sessions) in old {
            if !new.contains_key(target) {
                self.report.warn(
                    Check::Record,
                    format!("it drops {target}; users there stay on an older version"),
                );
                self.facts.targets.push(report::Target {
                    target: target.into(),
                    sessions: sessions.into_iter().collect(),
                    change: Change::Removed,
                });
            }
        }
    }

    /// `known` is the plugin in the trusted registry; `others` are all other
    /// plugins there with their publishers.
    pub fn publisher(&mut self, known: Option<&record::Plugin>, others: &[(String, String)]) {
        const CHECK: Check = Check::Publisher;
        let plugin = self.plugin;
        if let Some(known) = known {
            for (what, same) in [
                ("publisher", known.publisher.id == plugin.publisher.id),
                ("repository", known.repository == plugin.repository),
                ("badge", known.badge == plugin.badge),
            ] {
                if !same {
                    self.report.block(
                        CHECK,
                        format!(
                            "it changes the {what} of the plugin, which needs a separate review"
                        ),
                    );
                }
            }
            if known.publisher.name != plugin.publisher.name {
                self.report.warn(
                    CHECK,
                    format!("the publisher's name was {:?}", known.publisher.name),
                );
            }
        } else {
            self.report.warn(
                CHECK,
                "this is a new listing: check that the ID, name and texts do not pass for \
                 somebody else's",
            );
        }
        let id = plugin.id.to_ascii_lowercase();
        let inside = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|r| r.starts_with('.'));
        for (other, owner) in others {
            let lower = other.to_ascii_lowercase();
            if *owner != plugin.publisher.id && (inside(&id, &lower) || inside(&lower, &id)) {
                self.report.block(
                    CHECK,
                    format!("the ID shares a namespace with {other} of another publisher"),
                );
            }
        }

        let submitter = self.facts.submitter;
        let confirmed = self.policy.publishers.get(&plugin.publisher.id);
        match confirmed {
            None => self.report.block(
                CHECK,
                format!(
                    "no maintainer has confirmed the publisher {} in {}",
                    plugin.publisher.id,
                    super::POLICY_FILE
                ),
            ),
            Some(publisher) => {
                if !publisher.has(submitter) {
                    self.report.block(
                        CHECK,
                        format!("GitHub account {submitter} may not submit for this publisher"),
                    );
                }
                if let Some(who) = self.pushed_by.filter(|who| !publisher.has(*who)) {
                    self.report.block(
                        CHECK,
                        format!(
                            "GitHub account {who} pushed the latest commit and may not submit \
                             for this publisher"
                        ),
                    );
                }
            }
        }
        // The registry's own checks tie the badge to com.deckly.* IDs.
        if plugin.badge == Badge::Deckly && confirmed.is_some_and(|p| !p.deckly) {
            self.report.block(
                CHECK,
                "the Deckly badge and com.deckly.* IDs are the project's own",
            );
        }

        let answer = self.github().repository();
        let Some(found) = self.answer(CHECK, "the repository", answer) else {
            return;
        };
        self.facts.repository_id = Some(found.id);
        let name = self.github().name;
        if found.full_name != name {
            self.report.block(
                CHECK,
                format!(
                    "GitHub calls the repository {}, not {name}",
                    found.full_name
                ),
            );
        }
        if confirmed.is_some_and(|p| p.account != found.owner.id) {
            self.report.block(
                CHECK,
                format!(
                    "the repository belongs to GitHub account {}, not to the confirmed publisher",
                    found.owner.id
                ),
            );
        }
        if found.private {
            self.report.block(CHECK, "the repository is not public");
        }
        if found.archived {
            self.report
                .warn(CHECK, "the repository is archived: nobody will fix it");
        }
        if found.fork {
            self.report.warn(
                CHECK,
                "the repository is a fork: check that the original is named and its license kept",
            );
        }
        self.report.finished(CHECK);
    }

    pub fn license(&mut self) {
        const CHECK: Check = Check::License;
        let license = &self.release.license;
        match spdx::Expression::parse(license) {
            Err(e) => self.report.block(
                CHECK,
                format!(
                    "{license:?} is not an SPDX license expression: {}",
                    e.reason
                ),
            ),
            Ok(parsed) => {
                let open = parsed.evaluate(|part| {
                    let id = part.license.id();
                    id.is_some_and(|id| id.is_osi_approved() || id.is_fsf_free_libre())
                });
                if !open {
                    self.report.block(
                        CHECK,
                        format!("{license:?} is not an open license of the OSI or FSF lists"),
                    );
                }
            }
        }
        let answer = self.github().license(&self.release.source.revision);
        let Some(found) = self.answer(CHECK, "a license file at the source commit", answer) else {
            return;
        };
        // GitHub guesses from the text of one file, so this only warns.
        match found {
            Some(found) if found == *license => {}
            Some(found) => self.report.warn(
                CHECK,
                format!("GitHub takes the source's license file for {found}, not {license}"),
            ),
            None => self.report.warn(
                CHECK,
                "GitHub does not recognize the source's license file: compare it yourself",
            ),
        }
        self.report.finished(CHECK);
    }

    /// `new_files` are the files that the submission changes in `media`.
    pub fn images(&mut self, media: &Path, new_files: &[&str]) {
        const CHECK: Check = Check::Images;
        let mut used = BTreeSet::new();
        for recorded in self.release.media.images() {
            let name = &recorded.file;
            used.insert(name.as_str());
            if !recorded.redistributable {
                self.report.block(
                    CHECK,
                    format!("media/{name}: no permission to redistribute it"),
                );
            }
            let decoded = image::read(media, recorded)
                .and_then(|bytes| image::decode(&bytes).map_err(|e| format!("media/{name}: {e}")));
            if let Err(e) = decoded {
                self.report.block(CHECK, e);
            }
        }
        for file in new_files {
            if !used.contains(file) {
                self.report
                    .block(CHECK, format!("media/{file}: the release does not use it"));
            }
        }
        if self.release.media.screenshots.is_empty() {
            self.report.warn(CHECK, "there are no screenshots");
        }
        self.report.finished(CHECK);
    }

    /// The GitHub release and everything about its packages.
    pub fn packages(&mut self) {
        const CHECK: Check = Check::Release;
        let release = self.release;
        let tag = format!("v{}", release.version);
        let answer = self.github().tag(&tag);
        let commit = self.answer(CHECK, &format!("the tag {tag}"), answer);
        if let Some(commit) = &commit
            && *commit != release.source.revision
        {
            self.report.block(
                CHECK,
                format!("the tag {tag} names commit {commit}, not the recorded one"),
            );
        }
        let answer = self.github().release(&tag);
        let Some(found) = self.answer(CHECK, &format!("the release {tag}"), answer) else {
            return;
        };
        if found.draft || found.prerelease {
            self.report
                .block(CHECK, "it is a draft or pre-release on GitHub");
        }
        if !found.immutable {
            self.report.warn(
                CHECK,
                "the GitHub release is not immutable: if its files are replaced, installing \
                 fails until there is a new version",
            );
        }
        if commit.is_some() {
            self.report.finished(CHECK);
        }

        let mut complete = true;
        for package in &release.packages {
            complete &= self.package(package, &found.assets);
        }
        if complete {
            for check in [Check::Package, Check::Provenance, Check::Archive] {
                self.report.finished(check);
            }
            if !self.report.is_blocked(Check::Archive) {
                self.report.finished(Check::Manifest);
            }
        }
        self.facts.services.sort();
        self.facts.services.dedup();
    }

    /// Checks one package. Returns whether its bytes were the recorded ones,
    /// so that all checks could look at them.
    fn package(&mut self, package: &record::Package, assets: &[Asset]) -> bool {
        self.facts.packages.push(report::Package {
            url: package.url.clone(),
            bytes: package.bytes,
            sha256: package.sha256.clone(),
            ..report::Package::default()
        });
        let file = package.url.rsplit('/').next().unwrap_or_default();
        let recorded = |report: &mut Report, what: &str, found: &str| {
            report.block(
                Check::Package,
                format!("{file}: GitHub has a file with another {what}: {found}"),
            );
        };
        let Some(asset) = assets
            .iter()
            .find(|a| a.browser_download_url == package.url)
        else {
            self.report.block(
                Check::Package,
                format!("{file}: the GitHub release has no file at the recorded address"),
            );
            return false;
        };
        if asset.size != package.bytes {
            recorded(&mut self.report, "size", &asset.size.to_string());
            return false;
        }
        let digest = format!("sha256:{}", package.sha256);
        if let Some(found) = asset.digest.as_ref().filter(|d| **d != digest) {
            recorded(&mut self.report, "SHA-256", found);
            return false;
        }
        let answer = self.github().download(asset, package.bytes);
        let Some(bytes) = self.answer(Check::Package, file, answer) else {
            return false;
        };
        let found = deckly_catalog::sha256(&bytes);
        if bytes.len() as u64 != package.bytes || found != package.sha256 {
            recorded(&mut self.report, "SHA-256", &found);
            return false;
        }

        self.provenance(package, file, &bytes);
        match archive::read(&bytes, &self.plugin.id) {
            Ok(contents) => self.contents(package, file, &contents),
            Err(problems) => {
                for problem in problems {
                    self.report
                        .block(Check::Archive, format!("{file}: {problem}"));
                }
            }
        }
        true
    }

    fn provenance(&mut self, package: &record::Package, file: &str, bytes: &[u8]) {
        let saved = tempfile::NamedTempFile::new().and_then(|mut saved| {
            saved.write_all(bytes)?;
            saved.flush()?;
            Ok(saved)
        });
        let saved = match saved {
            Ok(saved) => saved,
            Err(e) => {
                self.report.block(
                    Check::Provenance,
                    format!("could not check {file}: cannot save it: {e}"),
                );
                return;
            }
        };
        let revision = &self.release.source.revision;
        let mut refusals = Vec::new();
        for builder in &self.policy.builders {
            let found =
                self.outside
                    .provenance(saved.path(), self.github().name, revision, builder);
            let found = match found {
                Ok(found) => found,
                Err(e) => {
                    // The path of the temporary copy is different each time.
                    let path = saved.path().canonicalize().unwrap_or_default();
                    let path = path.display().to_string();
                    refusals.push(e.replace(&path, file));
                    continue;
                }
            };
            // It hashed the copy on disk, which must be what was read here.
            if found.package_sha256 != package.sha256 {
                refusals.push("the evidence is about another file".into());
                continue;
            }
            let repository = self.facts.repository_id.map(|id| id.to_string());
            if repository.is_some_and(|id| id != found.repository_id) {
                refusals.push(format!(
                    "the evidence is about repository number {}, an earlier one of this name",
                    found.repository_id
                ));
                continue;
            }
            if let Some(facts) = self.facts.packages.last_mut() {
                facts.builder = Some(found.builder);
                facts.runs = found.runs;
                facts.runs.sort();
            }
            return;
        }
        for refusal in refusals {
            self.report
                .block(Check::Provenance, format!("{file}: {refusal}"));
        }
    }

    /// Holds the package's content against the record.
    fn contents(&mut self, package: &record::Package, file: &str, found: &archive::Contents) {
        if let Some(facts) = self.facts.packages.last_mut() {
            facts.expanded_bytes = Some(found.expanded);
            facts.files = Some(found.files.len());
        }
        let manifest = &found.manifest;
        self.facts.services.extend(manifest.services.clone());
        for problem in self.differences(package, manifest) {
            self.report
                .block(Check::Manifest, format!("{file}: {problem}"));
        }

        let publisher = &self.plugin.publisher.name;
        if manifest.author != *publisher {
            self.report.warn(
                Check::Manifest,
                format!(
                    "{file}: the manifest's author is {:?}, the publisher {publisher:?}",
                    manifest.author
                ),
            );
        }

        let plain = |path: &str| {
            let path = path.replace('\\', "/");
            path.strip_prefix("./").unwrap_or(&path).to_owned()
        };
        let mut programs = BTreeSet::new();
        for (target, path) in &manifest.programs {
            let path = plain(path);
            let report = &mut self.report;
            match found.files.get(&path) {
                None => report.block(
                    Check::Manifest,
                    format!("{file}: the program for {target}, {path:?}, is missing"),
                ),
                Some(item) if !archive::runs_on(&item.head, target) => report.block(
                    Check::Manifest,
                    format!("{file}: {path:?} is not a program for {target}"),
                ),
                Some(item) if !item.executable => report.warn(
                    Check::Manifest,
                    format!("{file}: {path:?} is not marked as executable"),
                ),
                Some(_) => {}
            }
            programs.insert(path);
        }
        let icons = std::iter::once(&manifest.icon).chain(
            manifest
                .actions
                .iter()
                .flat_map(|a| std::iter::once(&a.icon).chain(a.states.iter().map(|s| &s.image))),
        );
        let icons: BTreeSet<_> = icons.filter(|i| !i.is_empty()).map(|i| plain(i)).collect();
        for icon in icons {
            if found.files.get(&icon).is_none_or(|item| item.empty) {
                self.report.block(
                    Check::Manifest,
                    format!("{file}: the image {icon:?} is missing or empty"),
                );
            }
        }
        for (path, item) in &found.files {
            if !programs.contains(path) && archive::looks_executable(&item.head) {
                self.report.warn(
                    Check::Archive,
                    format!(
                        "{file}: {path:?} is a program or script that the manifest does not name"
                    ),
                );
            }
        }
        if let Some(path) = found.files.keys().find(|p| !p.is_ascii()) {
            self.report.warn(
                Check::Archive,
                format!(
                    "{file}: names like {path:?} are not plain ASCII and may look alike or \
                     collide on macOS"
                ),
            );
        }
    }

    fn differences(&self, package: &record::Package, manifest: &Manifest) -> Vec<String> {
        let release = self.release;
        let mut problems = Vec::new();
        for (what, found, recorded) in [
            ("ID", &manifest.id, &release.id),
            ("version", &manifest.version, &release.version.to_string()),
            ("name", &manifest.name, &release.name),
            ("license", &manifest.license, &release.license),
        ] {
            if found != recorded {
                problems.push(format!(
                    "the manifest's {what} is {found:?}, the record's {recorded:?}"
                ));
            }
        }
        if manifest.protocol != release.protocol {
            problems.push(format!(
                "the manifest's protocol is {}, the record's {}",
                manifest.protocol, release.protocol
            ));
        }
        if manifest.protocol > PROTOCOL {
            problems.push(format!(
                "no Deckly speaks protocol {} yet",
                manifest.protocol
            ));
        }
        let in_manifest: BTreeMap<_, _> =
            manifest.actions.iter().map(|a| (&a.id, &a.name)).collect();
        let in_record: BTreeMap<_, _> = release.actions.iter().map(|a| (&a.id, &a.name)).collect();
        for (id, name) in &in_manifest {
            match in_record.get(id) {
                None => problems.push(format!("the action {id} is not in the record")),
                Some(recorded) if recorded != name => problems.push(format!(
                    "the action {id} is named {name:?}, in the record {recorded:?}"
                )),
                Some(_) => {}
            }
        }
        for id in in_record.keys().filter(|id| !in_manifest.contains_key(*id)) {
            problems.push(format!("the action {id} is not in the manifest"));
        }
        let programs: BTreeSet<_> = manifest.programs.keys().collect();
        let recorded: BTreeSet<_> = package.targets.iter().map(|t| &t.target).collect();
        for target in programs.difference(&recorded) {
            problems.push(format!("its program for {target} is not in the record"));
        }
        for target in recorded.difference(&programs) {
            problems.push(format!("it has no program for {target}"));
        }
        problems
    }

    pub fn access(&mut self) {
        const CHECK: Check = Check::Access;
        let first = self.last.is_none();
        let map = |release: &'a record::Release| -> BTreeMap<&str, &str> {
            let access = release.access.iter();
            access.map(|a| (a.what.as_str(), a.why.as_str())).collect()
        };
        let old = self.last.map(map).unwrap_or_default();
        let new = map(self.release);
        for (what, why) in &new {
            let change = change(first, old.get(what), why);
            let text = match change {
                Change::Added => Some(format!("new access: {what}")),
                Change::Changed => Some(format!("another reason for access: {what}")),
                _ => None,
            };
            if let Some(text) = text {
                self.report.warn(CHECK, text);
            }
            self.facts.access.push(report::Access {
                what: (*what).into(),
                why: (*why).into(),
                change,
            });
        }
        for (what, why) in old {
            if !new.contains_key(what) {
                self.facts.access.push(report::Access {
                    what: what.into(),
                    why: why.into(),
                    change: Change::Removed,
                });
            }
        }
        self.facts.paid_services = self.release.paid_services.clone();
        for service in &self.release.paid_services {
            if self
                .last
                .is_some_and(|last| !last.paid_services.contains(service))
            {
                self.report
                    .warn(CHECK, format!("new paid service: {service}"));
            }
        }
        if new.is_empty() {
            self.report.warn(
                CHECK,
                "it declares no access: check that the source reaches no network, files or \
                 programs",
            );
        }
        self.report.finished(CHECK);
    }

    pub fn dependencies(&mut self) {
        const CHECK: Check = Check::Dependencies;
        let answer = self.github().lockfiles(&self.release.source.revision);
        let Some(locks) = self.answer(CHECK, "a Cargo.lock at the source commit", answer) else {
            return;
        };
        let mut found = Dependencies::default();
        let mut crates = Crates::new();
        let mut complete = true;
        for (path, lock) in &locks {
            let packages = match dependencies::read(lock, &mut crates) {
                Ok(packages) => packages,
                Err(e) => {
                    self.report
                        .block(CHECK, format!("could not check {path}: {e}"));
                    complete = false;
                    continue;
                }
            };
            found.lockfiles.push((path.clone(), packages));
            match dependencies::audit(self.outside, lock, packages) {
                Ok(audit) => {
                    for text in audit.vulnerabilities {
                        self.report.block(CHECK, format!("{path}: {text}"));
                    }
                    for text in audit.notices {
                        self.report.warn(CHECK, format!("{path}: {text}"));
                    }
                    found.database = audit.database;
                }
                Err(e) => {
                    self.report
                        .block(CHECK, format!("could not check {path} for advisories: {e}"));
                    complete = false;
                }
            }
        }
        found.other_sources = dependencies::other_sources(&crates);
        for text in &found.other_sources {
            self.report.warn(
                CHECK,
                format!("not from crates.io, so advisories may not cover it: {text}"),
            );
        }
        if let Some(last) = self.last {
            match self.earlier(&last.source.revision) {
                Ok(old) => found.changes = Some(dependencies::changes(&old, &crates)),
                Err(e) => self.report.warn(
                    CHECK,
                    format!("could not compare with the last published release: {e}"),
                ),
            }
        }
        self.facts.dependencies = Some(found);
        if complete {
            self.report.finished(CHECK);
        }
    }

    fn earlier(&self, revision: &str) -> Result<Crates, String> {
        let mut crates = Crates::new();
        let locks = self.github().lockfiles(revision).map_err(|e| match e {
            Failure::Missing => "its Cargo.lock is gone".to_owned(),
            Failure::NotRun(e) => e,
        })?;
        for (path, lock) in locks {
            dependencies::read(&lock, &mut crates).map_err(|e| format!("{path}: {e}"))?;
        }
        Ok(crates)
    }
}
