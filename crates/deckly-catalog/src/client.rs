//! Loading a catalog and its files.

use crate::limits::MAX_CATALOG_BYTES;
use crate::{CATALOG_FILE, Catalog, Details, Image, Offer, sha256};

/// Loads a catalog through `fetch`, which gets a path relative to the
/// catalog's base address and the largest size to accept. It should stop
/// reading beyond that size; the client checks the result either way.
///
/// Only the index is needed to search and to look for updates. The paths
/// never contain a query or an installed plugin's ID.
pub struct Client<F> {
    fetch: F,
}

impl<F: FnMut(&str, u64) -> Result<Vec<u8>, String>> Client<F> {
    pub fn new(fetch: F) -> Self {
        Self { fetch }
    }

    pub fn catalog(&mut self) -> Result<Catalog, String> {
        Catalog::parse(&(self.fetch)(CATALOG_FILE, MAX_CATALOG_BYTES)?)
    }

    pub fn details(&mut self, offer: &Offer) -> Result<Details, String> {
        let asset = &offer.release.details;
        let path = asset.details_path();
        let bytes = self.approved(&path, asset.bytes, &asset.sha256)?;
        let details: Details = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{path} is not valid: {:.200}", e.to_string()))?;
        if let Some(problem) = details.problems().first() {
            return Err(format!("{path} is not valid: {problem}"));
        }
        if details.id != offer.listing.id || details.version != offer.release.version {
            return Err(format!(
                "{path} belongs to {} {}",
                details.id, details.version
            ));
        }
        Ok(details)
    }

    /// The approved PNG file. Its pixels are not decoded; a decoder still
    /// has to hold to the recorded width and height.
    pub fn image(&mut self, image: &Image) -> Result<Vec<u8>, String> {
        self.approved(&image.path(), image.bytes, &image.sha256)
    }

    fn approved(&mut self, path: &str, size: u64, hash: &str) -> Result<Vec<u8>, String> {
        let bytes = (self.fetch)(path, size)?;
        if bytes.len() as u64 != size || sha256(&bytes) != hash {
            return Err(format!("{path} is not the approved file"));
        }
        Ok(bytes)
    }
}
