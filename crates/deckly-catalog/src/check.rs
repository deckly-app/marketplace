//! The rules of the format, for the registry before it publishes and for
//! the client after it downloads.

use crate::limits::*;
use crate::select::arch_and_os;
use crate::{Catalog, DecklyRange, Details, Image, Listing, Release};
use semver::Version;
use std::collections::BTreeSet;
use std::fmt::Display;

/// Collects a bounded report for one record.
#[derive(Default)]
pub(crate) struct Problems(Vec<String>);

impl Problems {
    pub fn first(&self) -> Option<&str> {
        self.0.first().map(String::as_str)
    }

    pub fn check(&mut self, ok: bool, problem: impl FnOnce() -> String) {
        if !ok && self.0.len() < 100 {
            self.0.push(problem());
        }
    }

    /// Text on one line.
    pub fn line(&mut self, what: &str, text: &str, max: usize) {
        self.check(!text.trim().is_empty(), || format!("{what} is empty"));
        self.check(text.chars().count() <= max, || {
            format!("{what} is longer than {max} characters")
        });
        self.check(!text.contains(char::is_control), || {
            format!("{what} has a control character")
        });
    }

    /// Text that may have several lines, or none.
    fn text(&mut self, what: &str, text: &str) {
        self.check(text.chars().count() <= MAX_LONG_TEXT_CHARS, || {
            format!("{what} is longer than {MAX_LONG_TEXT_CHARS} characters")
        });
        let control = |c: char| c.is_control() && c != '\n' && c != '\t';
        self.check(!text.contains(control), || {
            format!("{what} has a control character")
        });
    }

    fn count(&mut self, what: &str, count: usize, max: usize) {
        self.check(count <= max, || format!("more than {max} {what}"));
    }

    pub fn some(&mut self, what: &str, count: usize, max: usize) {
        self.check(count > 0, || format!("no {what}"));
        self.count(what, count, max);
    }

    fn unique<T: Ord + Display>(&mut self, what: &str, items: impl IntoIterator<Item = T>) {
        // Only index values that have passed their size and format checks.
        if !self.0.is_empty() {
            return;
        }
        let mut seen = BTreeSet::new();
        for item in items {
            let text = item.to_string();
            self.check(seen.insert(item), || {
                format!("{what}{} is listed twice", shorten(&text))
            });
        }
    }

    pub fn time(&mut self, what: &str, time: &str) {
        self.check(valid_time(time), || {
            format!("{what} is not a time like 2026-01-31T12:00:00Z")
        });
    }

    pub fn sha256(&mut self, what: &str, hash: &str) {
        self.check(hash.len() == 64 && is_lower_hex(hash), || {
            format!("{what} has no lowercase SHA-256")
        });
    }

    fn https(&mut self, what: &str, url: &str) {
        self.check(is_https(url), || {
            format!("{what} {:?} is not an https address", shorten(url))
        });
    }

    fn image(&mut self, what: &str, image: &Image, max: u64) {
        self.sha256(what, &image.sha256);
        self.check(image.bytes > 0, || format!("{what} is empty"));
        self.check(image.bytes <= max, || {
            format!("{what} is larger than {max} bytes")
        });
        let side = 1..=MAX_IMAGE_SIDE;
        self.check(
            side.contains(&image.width) && side.contains(&image.height),
            || format!("{what} is not 1 to {MAX_IMAGE_SIDE} pixels wide and high"),
        );
    }
}

/// The start of a text of unknown length, for a message.
fn shorten(text: &str) -> String {
    text.chars().take(200).collect()
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_https(url: &str) -> bool {
    url.len() <= MAX_URL_BYTES
        && url
            .strip_prefix("https://")
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
        && url.bytes().all(|b| b.is_ascii_graphic())
}

/// Whether `id` can be a plugin, action or publisher ID. The rule is the
/// plugin manifest's, and an ID also cannot end with a dot: Windows drops
/// it from folder names.
pub fn valid_id(id: &str) -> bool {
    (1..=MAX_ID_BYTES).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !id.starts_with('.')
        && !id.ends_with('.')
        && !id.contains("..")
}

/// Whether `time` has the one form of a time in these documents,
/// `YYYY-MM-DDTHH:MM:SSZ`. It is only shown, so nothing else is checked.
pub fn valid_time(time: &str) -> bool {
    const FORM: &[u8] = b"0000-00-00T00:00:00Z";
    time.len() == FORM.len()
        && time.bytes().zip(FORM).all(|(b, form)| match form {
            b'0' => b.is_ascii_digit(),
            _ => b == *form,
        })
}

/// Stable versions contain only three u64 components, at most 62 bytes.
pub fn stable_version(version: &Version) -> bool {
    version.pre.is_empty() && version.build.is_empty()
}

impl DecklyRange {
    pub(crate) fn problem(&self) -> Option<&'static str> {
        if !stable_version(&self.min) {
            return Some("deckly.min is not a stable version");
        }
        let below = self.below.as_ref()?;
        if !stable_version(below) {
            return Some("deckly.below is not a stable version");
        }
        (below <= &self.min).then_some("no Deckly version fits: `below` is not above `min`")
    }
}

impl Release {
    /// What is wrong with this release of the plugin `id`.
    pub fn problems(&self, id: &str) -> Vec<String> {
        let mut p = Problems::default();
        p.check(stable_version(&self.version), || {
            "release version is not a stable version".into()
        });
        if let Some(problem) = self.deckly.problem() {
            p.0.push(problem.into());
        }
        p.some("categories", self.categories.len(), MAX_CATEGORIES);
        p.count("tags", self.tags.len(), MAX_TAGS);
        p.some("actions", self.actions.len(), MAX_ACTIONS);
        p.some("packages", self.packages.len(), MAX_PACKAGES);
        if !p.0.is_empty() {
            return p.0;
        }
        let targets = || self.packages.iter().flat_map(|p| &p.targets);
        p.count("targets", targets().count(), MAX_TARGETS);
        if !p.0.is_empty() {
            return p.0;
        }
        p.line("the name", &self.name, MAX_NAME_CHARS);
        p.line("the summary", &self.summary, MAX_SUMMARY_CHARS);
        p.line("the license", &self.license, MAX_NAME_CHARS);
        for category in &self.categories {
            p.line("a category", category, MAX_NAME_CHARS);
        }
        for tag in &self.tags {
            p.line("a tag", tag, MAX_NAME_CHARS);
        }
        p.unique(
            "category ",
            self.categories.iter().map(|c| format!("{c:?}")),
        );
        p.unique("tag ", self.tags.iter().map(|t| format!("{t:?}")));

        for action in &self.actions {
            let own = action
                .id
                .strip_prefix(id)
                .is_some_and(|r| r.starts_with('.'));
            p.check(valid_id(&action.id) && own, || {
                let action = shorten(&action.id);
                format!("action {action:?} does not start with the plugin ID or is not valid")
            });
            p.line("an action name", &action.name, MAX_NAME_CHARS);
        }
        p.unique("action ", self.actions.iter().map(|a| &a.id));

        p.check(self.protocol > 0, || "protocol 0 does not exist".into());

        p.https("the repository", &self.source.repository);
        let revision = &self.source.revision;
        p.check(
            matches!(revision.len(), 40 | 64) && is_lower_hex(revision),
            || "the source revision is not a full commit hash".into(),
        );

        for package in &self.packages {
            p.https("the package", &package.url);
            p.sha256("a package", &package.sha256);
            p.check((1..=MAX_PACKAGE_BYTES).contains(&package.bytes), || {
                format!("a package's size is not 1 to {MAX_PACKAGE_BYTES} bytes")
            });
            p.check(!package.targets.is_empty(), || {
                "a package has no targets".into()
            });
        }
        for target in targets() {
            p.count("sessions", target.sessions.len(), MAX_SESSIONS);
            let triple = &target.target;
            let known = triple.len() <= MAX_SHORT_TEXT_BYTES
                && triple.bytes().all(|b| b.is_ascii_graphic());
            let Some((_, os)) = known.then(|| arch_and_os(triple)).flatten() else {
                p.check(false, || format!("unknown target {:?}", shorten(triple)));
                continue;
            };
            if os == "linux" {
                p.check(!target.sessions.is_empty(), || {
                    format!("target {triple} names no desktop session")
                });
            } else {
                p.check(target.sessions.is_empty(), || {
                    format!("target {triple} has no desktop sessions to name")
                });
            }
            p.unique("session ", target.sessions.iter().map(|s| format!("{s:?}")));
        }
        p.unique("target ", targets().map(|t| &t.target));

        p.image("the icon", &self.icon, MAX_ICON_BYTES);
        p.sha256("the details document", &self.details.sha256);
        p.check(
            (1..=MAX_DETAILS_BYTES).contains(&self.details.bytes),
            || format!("the details document is not 1 to {MAX_DETAILS_BYTES} bytes"),
        );
        p.0
    }
}

impl Details {
    /// What is wrong with this document.
    pub fn problems(&self) -> Vec<String> {
        let mut p = Problems::default();
        p.check(valid_id(&self.id), || "bad plugin ID".into());
        p.check(stable_version(&self.version), || {
            "release version is not a stable version".into()
        });
        p.count("access declarations", self.access.len(), MAX_ACCESS);
        p.count("paid services", self.paid_services.len(), MAX_PAID_SERVICES);
        p.count("screenshots", self.screenshots.len(), MAX_SCREENSHOTS);
        if !p.0.is_empty() {
            return p.0;
        }
        p.text("the description", &self.description);
        p.text("the changelog", &self.changelog);
        for access in &self.access {
            p.line("declared access", &access.what, MAX_ACCESS_CHARS);
            p.line("the reason for access", &access.why, MAX_ACCESS_CHARS);
        }
        for service in &self.paid_services {
            p.line("a paid service", service, MAX_NAME_CHARS);
        }
        p.https("the support address", &self.support_url);
        for image in &self.screenshots {
            p.image("a screenshot", image, MAX_SCREENSHOT_BYTES);
        }
        if let Some(image) = &self.banner {
            p.image("the banner", image, MAX_BANNER_BYTES);
        }
        p.0
    }
}

impl Listing {
    /// What is wrong with the listing itself; not with its releases.
    pub fn problems(&self) -> Vec<String> {
        let mut p = Problems::default();
        p.check(valid_id(&self.id), || {
            format!("bad plugin ID {:?}", shorten(&self.id))
        });
        p.check(valid_id(&self.publisher.id), || {
            format!("bad publisher ID {:?}", shorten(&self.publisher.id))
        });
        p.line("the publisher name", &self.publisher.name, MAX_NAME_CHARS);
        p.https("the repository", &self.repository);
        if let Some(deprecated) = &self.deprecated {
            p.line("the reason", &deprecated.reason, MAX_REASON_CHARS);
            p.time("since", &deprecated.since);
            let replacement = deprecated.replacement.as_ref();
            p.check(replacement.is_none_or(|id| valid_id(id)), || {
                "the replacement is not a plugin ID".into()
            });
        }
        p.count("releases", self.releases.len(), MAX_RELEASES);
        if p.0.is_empty() {
            p.check(
                self.releases.iter().all(|r| stable_version(&r.version)),
                || "release version is not a stable version".into(),
            );
            p.unique("version ", self.releases.iter().map(|r| &r.version));
        }
        p.0
    }
}

impl Catalog {
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.all().count() > MAX_LISTINGS {
            return Err(format!("more than {MAX_LISTINGS} listings"));
        }
        for withheld in self.unlisted.iter().chain(&self.suspended) {
            let mut p = Problems::default();
            p.line("the reason", &withheld.reason, MAX_REASON_CHARS);
            p.time("since", &withheld.since);
            if let Some(problem) = p.first() {
                return Err(format!("{}: {problem}", shorten(&withheld.listing.id)));
            }
        }
        let mut ids = BTreeSet::new();
        for listing in self.all() {
            if let Some(problem) = listing.problems().first() {
                return Err(format!("{}: {problem}", shorten(&listing.id)));
            }
            if !ids.insert(listing.id.to_ascii_lowercase()) {
                return Err(format!("plugin {} is listed twice", listing.id));
            }
            for release in &listing.releases {
                if let Some(problem) = release.problems(&listing.id).first() {
                    return Err(format!("{} {}: {problem}", listing.id, release.version));
                }
            }
        }
        Ok(())
    }
}
