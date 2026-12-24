//! Local search, and which release a computer is offered.

use crate::{Catalog, Listing, Package, Release, Session, Withheld};
use semver::Version;

/// The computer and the Deckly that ask.
#[derive(Clone, Debug)]
pub struct Host {
    /// The target triple Deckly was built for.
    pub target: String,
    /// The desktop session; `None` outside Linux.
    pub session: Option<Session>,
    pub deckly: Version,
    /// The newest plugin protocol this Deckly speaks.
    pub protocol: u32,
}

/// A release that works on the host, with the package to install.
#[derive(Clone, Copy, Debug)]
pub struct Offer<'a> {
    pub listing: &'a Listing,
    pub release: &'a Release,
    pub package: &'a Package,
}

impl Host {
    fn deckly_fits(&self, release: &Release) -> bool {
        let range = &release.deckly;
        range.problem().is_none()
            && self.deckly >= range.min
            && range.below.as_ref().is_none_or(|v| self.deckly < *v)
    }
}

impl Release {
    /// The package to install on `host`, if the release works there.
    ///
    /// The target is chosen as Deckly chooses the program to start: the
    /// exact triple, else the first for the same processor and system. Only
    /// then its sessions are checked, so an offer never relies on a program
    /// that Deckly would not start.
    pub fn package_for(&self, host: &Host) -> Option<&Package> {
        if !host.deckly_fits(self) || self.protocol > host.protocol {
            return None;
        }
        let targets = || {
            self.packages
                .iter()
                .flat_map(|p| p.targets.iter().map(move |t| (p, t)))
        };
        let (package, target) = targets()
            .find(|(_, t)| t.target == host.target)
            .or_else(|| {
                let system = arch_and_os(&host.target)?;
                targets()
                    .filter(|(_, t)| arch_and_os(&t.target) == Some(system))
                    .min_by_key(|(_, t)| &t.target)
            })?;
        let fits = target.sessions.is_empty()
            || host.session.is_some_and(|s| target.sessions.contains(&s));
        fits.then_some(package)
    }

    fn matches(&self, listing: &Listing, words: &[String]) -> bool {
        let texts: Vec<String> = [
            &listing.id,
            &listing.publisher.name,
            &self.name,
            &self.summary,
        ]
        .into_iter()
        .chain(&self.categories)
        .chain(&self.tags)
        .chain(self.actions.iter().map(|a| &a.name))
        .map(|t| t.to_lowercase())
        .collect();
        words.iter().all(|w| texts.iter().any(|t| t.contains(w)))
    }
}

/// The processor and system of a target triple.
pub(crate) fn arch_and_os(target: &str) -> Option<(&str, &str)> {
    let mut parts = target.split('-');
    let arch = parts.next()?;
    let os = parts.find(|p| ["linux", "windows", "darwin"].contains(p))?;
    Some((arch, os))
}

impl Listing {
    /// The newest release that works on `host`.
    pub fn offer(&self, host: &Host) -> Option<Offer<'_>> {
        self.releases
            .iter()
            .filter_map(|release| Some((release, release.package_for(host)?)))
            .max_by_key(|(release, _)| &release.version)
            .map(|(release, package)| Offer {
                listing: self,
                release,
                package,
            })
    }
}

impl Catalog {
    /// The offers for `host` whose texts contain every word of `query`:
    /// matches in the name first, then by name and ID.
    pub fn search(&self, query: &str, host: &Host) -> Vec<Offer<'_>> {
        search(&self.listings, query, host)
    }

    /// What the suspended listings would offer, found like [`Self::search`].
    /// To show with the reason: nothing here can be installed.
    pub fn search_suspended(&self, query: &str, host: &Host) -> Vec<(&Withheld, &Release)> {
        search(self.suspended.iter().map(|w| &w.listing), query, host)
            .into_iter()
            .filter_map(|offer| {
                let mut all = self.suspended.iter();
                let withheld = all.find(|w| w.listing.id == offer.listing.id)?;
                Some((withheld, offer.release))
            })
            .collect()
    }

    /// The newest release for a copy of the plugin `id` that the user has.
    /// It may be the one they have, or an older one. Unlisted plugins still
    /// get updates, suspended ones do not.
    pub fn update(&self, id: &str, host: &Host) -> Option<Offer<'_>> {
        let unlisted = self.unlisted.iter().map(|w| &w.listing);
        let listing = self.listings.iter().chain(unlisted).find(|l| l.id == id)?;
        listing.offer(host)
    }
}

fn search<'a>(
    listings: impl IntoIterator<Item = &'a Listing>,
    query: &str,
    host: &Host,
) -> Vec<Offer<'a>> {
    let query = query.to_lowercase();
    let words: Vec<String> = query.split_whitespace().map(String::from).collect();
    let mut found: Vec<_> = listings
        .into_iter()
        .filter_map(|l| l.offer(host))
        .filter(|o| o.release.matches(o.listing, &words))
        .map(|o| {
            let name = o.release.name.to_lowercase();
            let elsewhere = !words.iter().all(|w| name.contains(w));
            ((elsewhere, name, &o.listing.id), o)
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| a.cmp(b));
    found.into_iter().map(|(_, offer)| offer).collect()
}
