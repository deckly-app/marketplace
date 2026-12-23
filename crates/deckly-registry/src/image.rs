//! Checking an approved image against its record.

use crate::{read, record};
use std::path::Path;

/// A plain PNG file name.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 128
        && name.ends_with(".png")
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Reads the image in `media` if it is exactly the recorded one.
pub fn read(media: &Path, image: &record::Image) -> Result<Vec<u8>, String> {
    let name = &image.file;
    let bytes = read::file(&media.join(name), deckly_catalog::limits::MAX_BANNER_BYTES)
        .map_err(|e| format!("media/{name}: {e}"))?;
    if bytes.len() as u64 != image.bytes || deckly_catalog::sha256(&bytes) != image.sha256 {
        return Err(format!(
            "media/{name} does not match its recorded size and SHA-256"
        ));
    }
    let (width, height) = png_size(&bytes).ok_or_else(|| format!("media/{name} is not a PNG"))?;
    if (width, height) != (image.width, image.height) {
        return Err(format!(
            "media/{name} is {width}x{height}, not {}x{}",
            image.width, image.height
        ));
    }
    Ok(bytes)
}

/// Width and height from the PNG header. The pixels are not decoded.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")?;
    let (width, rest) = header.split_first_chunk()?;
    let (height, _) = rest.split_first_chunk()?;
    Some((u32::from_be_bytes(*width), u32::from_be_bytes(*height)))
}
