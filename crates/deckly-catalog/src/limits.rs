//! Every bound of the catalog format. The registry never publishes more,
//! and a client refuses more.

/// Largest `catalog.json`.
pub const MAX_CATALOG_BYTES: u64 = 16 * 1024 * 1024;
/// Largest details document.
pub const MAX_DETAILS_BYTES: u64 = 256 * 1024;
pub const MAX_LISTINGS: usize = 10_000;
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
pub const MAX_ACCESS: usize = 32;
pub const MAX_PAID_SERVICES: usize = 16;
pub const MAX_SCREENSHOTS: usize = 5;

pub const MAX_PACKAGE_BYTES: u64 = 100_000_000;
pub const MAX_ICON_BYTES: u64 = 512_000;
pub const MAX_SCREENSHOT_BYTES: u64 = 3_000_000;
pub const MAX_BANNER_BYTES: u64 = 5_000_000;
/// Largest side of an image.
pub const MAX_IMAGE_SIDE: u32 = 4096;
