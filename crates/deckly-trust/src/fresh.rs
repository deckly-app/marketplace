//! What a snapshot that was just checked with its host allows.

use crate::Snapshot;
use deckly_catalog::{Offer, Package, Publisher, Release};
use std::time::{Instant, SystemTime};

/// A snapshot that was checked with its host in this run of the program.
/// Only [`Store::refresh`](crate::Store::refresh) makes one, and nothing
/// saves it: after a restart there is a [`Snapshot`] to browse until the
/// next refresh.
#[derive(Debug)]
pub struct Fresh {
    snapshot: Snapshot,
    validity: Validity,
}

impl Fresh {
    pub(crate) fn new(snapshot: Snapshot, started: Started) -> Self {
        Self {
            validity: Validity {
                started,
                expires: snapshot.expires,
            },
            snapshot,
        }
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Allows a new install or update of `offer`, which may come from an
    /// older snapshot. An error when this one has expired, or no longer
    /// lists exactly that release and package from the same publisher.
    pub fn authorize(&self, offer: &Offer) -> Result<Authorization, String> {
        self.validity.check()?;
        let listing = self.snapshot.catalog.listings.iter().find(|listing| {
            listing.id == offer.listing.id
                && listing.publisher.id == offer.listing.publisher.id
                && listing.repository == offer.listing.repository
        });
        let current = listing.and_then(|listing| {
            let release = listing.releases.iter().find(|r| *r == offer.release)?;
            let package = release.packages.iter().find(|p| *p == offer.package)?;
            Some((listing, release, package))
        });
        let (listing, release, package) = current.ok_or_else(|| {
            format!(
                "{} {} has changed or is no longer listed",
                offer.listing.id, offer.release.version
            )
        })?;
        Ok(Authorization {
            plugin: listing.id.clone(),
            publisher: listing.publisher.clone(),
            release: release.clone(),
            package: package.clone(),
            validity: self.validity.clone(),
        })
    }
}

/// Permission to install one package, until its snapshot expires. It says
/// nothing about the downloaded file: compare that with [`Self::package`].
#[derive(Clone, Debug)]
pub struct Authorization {
    plugin: String,
    publisher: Publisher,
    release: Release,
    package: Package,
    validity: Validity,
}

impl Authorization {
    /// Whether it still holds. Ask again right before the installed plugin
    /// is changed, since a download can take longer than what was left.
    pub fn check(&self) -> Result<(), String> {
        self.validity.check()
    }

    /// The plugin ID.
    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    pub fn publisher(&self) -> &Publisher {
        &self.publisher
    }

    pub fn release(&self) -> &Release {
        &self.release
    }

    pub fn package(&self) -> &Package {
        &self.package
    }
}

/// The start of a refresh by the computer's clock and by the running time.
#[derive(Clone, Debug)]
pub(crate) struct Started {
    clock: fn() -> SystemTime,
    pub time: SystemTime,
    running: Instant,
}

impl Started {
    pub fn now(clock: fn() -> SystemTime) -> Self {
        Self {
            clock,
            time: clock(),
            running: Instant::now(),
        }
    }
}

#[derive(Clone, Debug)]
struct Validity {
    started: Started,
    expires: SystemTime,
}

impl Validity {
    fn check(&self) -> Result<(), String> {
        // Setting the clock back does not gain time. The running time alone
        // is not enough: on some systems it stops during sleep.
        let start = &self.started;
        let now = (start.clock)().max(start.time + start.running.elapsed());
        if now < self.expires {
            Ok(())
        } else {
            Err("the catalog has expired since it was loaded".into())
        }
    }
}
