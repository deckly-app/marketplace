//! Small pictures for the cards. A screenshot has up to 3 MB, and the home
//! page shows one for every plugin.

use crate::read;
use deckly_catalog::limits::MAX_SCREENSHOT_BYTES;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Rgb, RgbImage};
use std::io::Cursor;
use std::path::Path;

/// Twice the width of most cards, for sharp screens.
const SIZE: (u32, u32) = (640, 360);
/// Behind transparent pictures, as JPEG has no transparency.
const BEHIND: u8 = 0x22;

/// The PNG at `path`, cut to the shape of a card, as a JPEG.
pub fn make(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = read::file(path, MAX_SCREENSHOT_BYTES)?;
    // The reader's own limits bound the memory.
    let image = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png)
        .decode()
        .map_err(|e| e.to_string())?;
    let small = image.resize_to_fill(SIZE.0, SIZE.1, FilterType::Triangle);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 85)
        .encode_image(&opaque(&small))
        .map_err(|e| e.to_string())?;
    Ok(jpeg)
}

fn opaque(image: &DynamicImage) -> RgbImage {
    let image = image.to_rgba8();
    let mut out = RgbImage::new(image.width(), image.height());
    for (from, to) in image.pixels().zip(out.pixels_mut()) {
        let [r, g, b, a] = from.0;
        let mix = |c: u8| {
            let sum = u32::from(c) * u32::from(a) + u32::from(BEHIND) * (255 - u32::from(a));
            u8::try_from(sum / 255).unwrap_or(u8::MAX)
        };
        *to = Rgb([mix(r), mix(g), mix(b)]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    #[test]
    fn transparent_pixels_get_the_dark_ground() {
        let clear = DynamicImage::ImageRgba8(RgbaImage::new(1, 1));
        assert_eq!(opaque(&clear).into_raw(), [BEHIND; 3]);
    }
}
