//! What a snapshot that was just checked with its host allows.

use crate::trust::Position;
use crate::{Snapshot, Store};
use deckly_catalog::{Offer, Package, Publisher, Release, Withheld};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    pub(crate) fn new(
        snapshot: Snapshot,
        started: Started,
        store: Store,
        position: Position,
    ) -> Self {
        Self {
            validity: Validity {
                started,
                expires: snapshot.expires,
                expired: Arc::default(),
                store,
                position,
            },
            snapshot,
        }
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Allows a new install or update of `offer`, which may come from an
    /// older snapshot. An error when this one has expired or was replaced,
    /// or does not list exactly that release and package from the same
    /// publisher. The error names a suspension or revocation.
    pub fn authorize(&self, offer: &Offer) -> Result<Authorization, String> {
        self.allow(offer, &[])
    }

    /// The same for a plugin that the user already has. This also allows an
    /// update of one that is no longer listed.
    pub fn authorize_update(&self, offer: &Offer) -> Result<Authorization, String> {
        self.allow(offer, &self.snapshot.catalog.unlisted)
    }

    fn allow(&self, offer: &Offer, unlisted: &[Withheld]) -> Result<Authorization, String> {
        self.validity.check()?;
        let id = &offer.listing.id;
        if let Some(revoked) = self.snapshot.revocations.of(&offer.package.sha256) {
            return Err(format!(
                "{id} {} is revoked: {}",
                offer.release.version, revoked.reason
            ));
        }
        let catalog = &self.snapshot.catalog;
        if let Some(suspended) = catalog.suspended.iter().find(|w| w.listing.id == *id) {
            return Err(format!("{id} is suspended: {}", suspended.reason));
        }
        let unlisted = unlisted.iter().map(|w| &w.listing);
        let listing = catalog.listings.iter().chain(unlisted).find(|listing| {
            listing.id == *id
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
                "{id} {} has changed or is no longer listed",
                offer.release.version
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

/// Permission to install one package, until its snapshot expires or a newer
/// one is known. It says nothing about the downloaded file: compare that with
/// [`Self::package`].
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
    /// is changed. A download can take longer than what was left, and another
    /// refresh, also by another process, can bring a newer catalog. In that
    /// case the newest [`Fresh`] may allow the same offer again.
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
    pub fn new(clock: fn() -> SystemTime) -> Self {
        Self {
            clock,
            time: clock(),
            running: Instant::now(),
        }
    }

    /// The time now. Setting the clock back does not gain time. The running
    /// time alone is not enough: on some systems it stops during sleep.
    pub fn now(&self) -> SystemTime {
        (self.clock)().max(self.time + self.running.elapsed())
    }
}

#[derive(Clone, Debug)]
struct Validity {
    started: Started,
    expires: SystemTime,
    /// Expiry is final, also if the clock is set back afterwards. Shared by
    /// everything that came from the same refresh.
    expired: Arc<AtomicBool>,
    store: Store,
    position: Position,
}

impl Validity {
    fn check(&self) -> Result<(), String> {
        if self.started.now() >= self.expires {
            self.expired.store(true, Ordering::Relaxed);
        }
        if self.expired.load(Ordering::Relaxed) {
            return Err("the catalog has expired since it was loaded".into());
        }
        // The store and not this process knows what is newest.
        if self.store.trust()?.position() != self.position {
            return Err("a newer catalog has replaced the one that was loaded".into());
        }
        Ok(())
    }
}
