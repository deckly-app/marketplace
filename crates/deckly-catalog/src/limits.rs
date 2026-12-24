//! Every bound of the catalog format. The registry never publishes more,
//! and a client refuses more.

use serde::de::{Deserialize, Deserializer, Error, IgnoredAny, SeqAccess, Visitor};
use std::fmt;
use std::marker::PhantomData;

/// Largest `catalog.json`.
pub const MAX_CATALOG_BYTES: u64 = 16 * 1024 * 1024;
/// Largest details document.
pub const MAX_DETAILS_BYTES: u64 = 256 * 1024;
/// Largest `revocations.json`.
pub const MAX_REVOCATIONS_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_LISTINGS: usize = 10_000;
pub const MAX_REVOCATIONS: usize = 10_000;
/// Releases of one plugin.
pub const MAX_RELEASES: usize = 1_000;

/// Plugin, action and publisher IDs.
pub const MAX_ID_BYTES: usize = 128;
/// Target triples and versions.
pub const MAX_SHORT_TEXT_BYTES: usize = 128;
pub const MAX_URL_BYTES: usize = 2048;
/// Names, licenses, categories, tags and services.
pub const MAX_NAME_CHARS: usize = 200;
pub const MAX_SUMMARY_CHARS: usize = 200;
/// Why a listing or a release is not on offer.
pub const MAX_REASON_CHARS: usize = 500;
/// Descriptions and changelogs.
pub const MAX_LONG_TEXT_CHARS: usize = 5_000;
/// One line of declared access.
pub const MAX_ACCESS_CHARS: usize = 500;

pub const MAX_CATEGORIES: usize = 3;
pub const MAX_TAGS: usize = 10;
pub const MAX_ACTIONS: usize = 256;
/// Packages of one release.
pub const MAX_PACKAGES: usize = 16;
/// Targets of one release.
pub const MAX_TARGETS: usize = 32;
pub const MAX_SESSIONS: usize = 2;
pub const MAX_ACCESS: usize = 32;
pub const MAX_PAID_SERVICES: usize = 16;
pub const MAX_SCREENSHOTS: usize = 5;

pub const MAX_PACKAGE_BYTES: u64 = 100_000_000;
pub const MAX_ICON_BYTES: u64 = 512_000;
pub const MAX_SCREENSHOT_BYTES: u64 = 3_000_000;
pub const MAX_BANNER_BYTES: u64 = 5_000_000;
/// Largest side of an image.
pub const MAX_IMAGE_SIDE: u32 = 4096;

// A byte limit alone still lets a short JSON array of empty strings allocate
// many times its size. Stop decoding before sorting or copying the list.
struct List<T> {
    what: &'static str,
    max: usize,
    item: PhantomData<T>,
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for List<T> {
    type Value = Vec<T>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "a list of {}", self.what)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
        let mut items = Vec::new();
        while items.len() < self.max {
            let Some(item) = seq.next_element()? else {
                return Ok(items);
            };
            items.push(item);
        }
        if seq.next_element::<IgnoredAny>()?.is_some() {
            return Err(A::Error::custom(format!(
                "more than {} {}",
                self.max, self.what
            )));
        }
        Ok(items)
    }
}

// Serde field readers shared with the registry's stricter record types.
macro_rules! list {
    ($field:ident, $max:ident, $what:literal) => {
        pub fn $field<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
            d: D,
        ) -> Result<Vec<T>, D::Error> {
            d.deserialize_seq(List {
                what: $what,
                max: $max,
                item: PhantomData,
            })
        }
    };
}

list!(listings, MAX_LISTINGS, "listings");
list!(revocations, MAX_REVOCATIONS, "revocations");
list!(releases, MAX_RELEASES, "releases");
list!(categories, MAX_CATEGORIES, "categories");
list!(tags, MAX_TAGS, "tags");
list!(actions, MAX_ACTIONS, "actions");
list!(packages, MAX_PACKAGES, "packages");
list!(targets, MAX_TARGETS, "targets");
list!(sessions, MAX_SESSIONS, "sessions");
list!(access, MAX_ACCESS, "access declarations");
list!(paid_services, MAX_PAID_SERVICES, "paid services");
list!(screenshots, MAX_SCREENSHOTS, "screenshots");
