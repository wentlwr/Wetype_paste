//! Windows stores bitmap pixels as a packed DIB (no BMP file header).
use super::super::image;
use ::image::{
    codecs::bmp::{BmpDecoder, BmpEncoder},
    DynamicImage, ExtendedColorType, ImageDecoder,
};
use anyhow::{ensure, Result};
use std::io::Cursor;

// Allow 32 megapixels of uncompressed BGRA plus headers and palette. Only
// the resulting PNG must fit the much smaller device-group transfer limit.
pub(super) const MAX_DIB: usize = 32 * 1024 * 1024 * 4 + 4096;

pub(super) fn to_png(mut dib: Vec<u8>) -> Result<Vec<u8>> {
    // V4/V5 include the BI_BITFIELDS masks inside the header. Present the
    // equivalent V3 header to image's headerless decoder so it doesn't skip
    // a second set of masks at the start of the pixel array.
    ensure!((20..=MAX_DIB).contains(&dib.len()), "DIB 大小无效");
    let header = u32::from_le_bytes(dib[..4].try_into().unwrap()) as usize;
    let offset = if matches!(header, 108 | 124) && dib[16..20] == 3u32.to_le_bytes() {
        ensure!(dib.len() >= header, "DIB 头不完整");
        let start = header - 56;
        dib.copy_within(..56, start);
        dib[start..start + 4].copy_from_slice(&56u32.to_le_bytes());
        start
    } else {
        0
    };
    let mut decoder = BmpDecoder::new_without_file_header(Cursor::new(&dib[offset..]))?;
    let (width, height) = decoder.dimensions();
    image::check_dimensions(width, height)?;
    decoder.set_limits(image::limits())?;
    image::png(&DynamicImage::from_decoder(decoder)?)
}

pub(super) fn encode(image: DynamicImage) -> Result<Vec<u8>> {
    let pixels = image.into_rgba8();
    let mut bmp = Vec::with_capacity(122 + pixels.len());
    BmpEncoder::new(&mut bmp).encode(
        pixels.as_raw(),
        pixels.width(),
        pixels.height(),
        ExtendedColorType::Rgba8,
    )?;
    // Exclude the 14-byte BITMAPFILEHEADER, retaining the V4 header and
    // explicit RGBA masks for applications that don't support PNG.
    bmp.drain(..14);
    Ok(bmp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::image::{Rgba, RgbaImage};

    #[test]
    fn packed_bitmap_round_trip_preserves_alpha_channels_and_orientation() {
        let pixels = RgbaImage::from_fn(3, 2, |x, y| Rgba([x as u8 * 50, y as u8, 200, 88]));
        let dib = encode(pixels.clone().into()).unwrap();
        assert_eq!(&dib[..4], &108u32.to_le_bytes());
        let mut v5 = dib.clone();
        v5[..4].copy_from_slice(&124u32.to_le_bytes());
        v5.splice(108..108, [0; 16]);
        for input in [dib, v5] {
            let png = to_png(input).unwrap();
            assert_eq!(image::decode(&png).unwrap().into_rgba8(), pixels);
        }
    }

    #[test]
    fn legacy_top_down_screenshots_ignore_row_padding_and_unused_alpha() {
        for depth in [24u16, 32] {
            // BITMAPINFOHEADER, BI_RGB. Both rows occupy four bytes. The
            // fourth byte is alignment padding or an unused channel, not alpha.
            let mut dib = vec![0; 40];
            dib[..4].copy_from_slice(&40u32.to_le_bytes());
            dib[4..8].copy_from_slice(&1i32.to_le_bytes());
            dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
            dib[12..14].copy_from_slice(&1u16.to_le_bytes());
            dib[14..16].copy_from_slice(&depth.to_le_bytes());
            dib.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
            let pixels = image::decode(&to_png(dib).unwrap()).unwrap().into_rgba8();
            assert_eq!(pixels.dimensions(), (1, 2));
            assert_eq!(pixels[(0, 0)], Rgba([255, 0, 0, 255]));
            assert_eq!(pixels[(0, 1)], Rgba([0, 0, 255, 255]));
        }
    }

    #[test]
    fn invalid_or_oversized_headers_are_rejected_before_allocating_pixels() {
        assert!(to_png(vec![0; 12]).is_err());
        let mut data = encode(DynamicImage::new_rgb8(1, 1)).unwrap();
        data[4..8].copy_from_slice(&20000u32.to_le_bytes());
        assert!(to_png(data).is_err());
    }
}
