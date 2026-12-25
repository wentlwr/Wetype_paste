//! Decode untrusted clipboard data off the async runtime, once per new copy.
//! All desktop writers expose PNG, including when the sender offered JPEG/TIFF.
use super::MAX_IMAGE_BYTES;
use ::image::{codecs::png::PngEncoder, DynamicImage, ImageDecoder, ImageReader, Limits};
use anyhow::{ensure, Context, Result};
use std::io::{self, Cursor, Write};
use std::sync::Arc;

const MAX_EDGE: u32 = 16_384;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;

pub(super) fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits
}

pub(super) fn check_dimensions(width: u32, height: u32) -> Result<()> {
    limits().check_dimensions(width, height)?;
    ensure!(
        (1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height))),
        "图片像素数超出限制"
    );
    Ok(())
}

pub(super) fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(limits());
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height)?;
    limits().reserve(decoder.total_bytes())?;
    let orientation = decoder.orientation()?;
    let mut pixels = DynamicImage::from_decoder(decoder)?;
    pixels.apply_orientation(orientation);
    Ok(pixels)
}

// Stop as soon as conversion would exceed the transport limit, even if the
// source is a compact JPEG that expands to a very large PNG.
struct PngBuffer(Vec<u8>);
impl Write for PngBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > MAX_IMAGE_BYTES - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn png(image: &DynamicImage) -> Result<Vec<u8>> {
    let mut out = PngBuffer(Vec::new());
    image.write_with_encoder(PngEncoder::new(&mut out))?;
    Ok(out.0)
}

pub(super) fn to_png(bytes: &[u8]) -> Result<Vec<u8>> {
    png(&decode(bytes)?)
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// GlobalSize can include padding, and some PNG decoders accept trailing data
/// or a missing IEND. Use the same exact bytes on every platform so a Windows
/// readback of an incoming image cannot be mistaken for a new copy.
pub(super) fn png_payload(block: &[u8]) -> Option<&[u8]> {
    let bytes = &block[..block.len().min(MAX_IMAGE_BYTES)];
    bytes.strip_prefix(PNG_SIGNATURE)?;
    let mut pos = PNG_SIGNATURE.len();
    loop {
        let header = bytes.get(pos..pos + 8)?;
        let size = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let end = (pos + 12).checked_add(size)?;
        if end > bytes.len() {
            return None;
        }
        if &header[4..] == b"IEND" {
            return (size == 0).then_some(&bytes[..end]);
        }
        pos = end;
    }
}

pub(crate) async fn prepare(bytes: Arc<[u8]>) -> Result<Arc<[u8]>> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= MAX_IMAGE_BYTES,
        "图片为空或超过 16 MiB"
    );
    tokio::task::spawn_blocking(move || {
        if bytes.starts_with(PNG_SIGNATURE) {
            // Verify the pixels too. Preserve original bytes for lossless
            // round-trips and exact comparisons with the next clipboard read.
            let payload = png_payload(&bytes).context("PNG 数据不完整")?;
            decode(payload)?;
            Ok(if payload.len() == bytes.len() {
                bytes
            } else {
                Arc::from(payload)
            })
        } else {
            Ok(Arc::from(to_png(&bytes)?))
        }
    })
    .await
    .context("图片处理任务异常退出")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::image::{ImageFormat, Rgba, RgbaImage};

    #[tokio::test]
    async fn png_has_a_single_stable_boundary_across_clipboards() {
        let original = png(&DynamicImage::new_rgba8(3, 2)).unwrap();
        let mut padded = original.clone();
        padded.extend_from_slice(b"padding");
        let normalized = prepare(padded.into()).await.unwrap();
        assert_eq!(normalized.as_ref(), original);
        assert_eq!(png_payload(&normalized), Some(normalized.as_ref()));
        for missing in [1, 12] {
            let truncated = &original[..original.len() - missing];
            assert!(prepare(truncated.into()).await.is_err());
        }
        assert!(png_payload(b"\x89PNG\r\n\x1a\n\xff\xff\xff\xffIDAT").is_none());
    }

    #[tokio::test]
    async fn verifies_png_without_reencoding_and_converts_other_formats() {
        let pixels = RgbaImage::from_fn(3, 2, |x, y| Rgba([x as u8, y as u8, 200, 100]));
        let original = DynamicImage::ImageRgba8(pixels.clone());
        let bytes: Arc<[u8]> = png(&original).unwrap().into();
        assert!(Arc::ptr_eq(&bytes, &prepare(bytes.clone()).await.unwrap()));
        for format in [
            ImageFormat::Bmp,
            ImageFormat::WebP,
            ImageFormat::Tiff,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
        ] {
            let mut data = Cursor::new(Vec::new());
            original.write_to(&mut data, format).unwrap();
            let result = prepare(data.into_inner().into()).await.unwrap();
            assert_eq!(::image::guess_format(&result).unwrap(), ImageFormat::Png);
            let decoded = decode(&result).unwrap().into_rgba8();
            assert_eq!(decoded.dimensions(), pixels.dimensions());
            if matches!(
                format,
                ImageFormat::Bmp | ImageFormat::WebP | ImageFormat::Tiff
            ) {
                assert_eq!(decoded, pixels);
            }
        }
    }

    #[tokio::test]
    async fn rejects_bad_images_and_bounds_memory_on_both_sides() {
        for bad in [
            vec![],
            b"bad".to_vec(),
            PNG_SIGNATURE.to_vec(),
            vec![1; MAX_IMAGE_BYTES + 1],
        ] {
            assert!(prepare(bad.into()).await.is_err());
        }
        assert!(check_dimensions(8192, 4096).is_ok());
        assert!(check_dimensions(8192, 4097).is_err());
        assert!(check_dimensions(0, 1).is_err());
        let wide = png(&DynamicImage::new_rgb8(MAX_EDGE + 1, 1)).unwrap();
        assert!(decode(&wide).is_err());
        let mut out = PngBuffer(vec![0; MAX_IMAGE_BYTES - 1]);
        assert!(out.write_all(&[0, 0]).is_err());
        assert!(out.write_all(&[0]).is_ok());
    }
}
