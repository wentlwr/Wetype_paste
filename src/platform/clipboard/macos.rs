//! AppKit returns the original pasteboard bytes, including PNG alpha. A
//! blocking worker owns all Objective-C objects for one read or write.
use super::{image, native_cache, Content, MAX_IMAGE_BYTES, MAX_TEXT_CAPTURE};
use anyhow::{ensure, Context, Result};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSPasteboard;
use objc2_foundation::{ns_string, NSArray, NSData, NSString};

// Uncompressed 4K TIFF screenshots routinely exceed the encoded upload limit.
const MAX_BITMAP_CAPTURE: usize = 32 * 1024 * 1024 * 4 + 1024 * 1024;

fn image_type(types: &NSArray<NSString>) -> Option<&'static NSString> {
    [
        ns_string!("public.png"),
        ns_string!("public.tiff"),
        ns_string!("public.jpeg"),
        ns_string!("org.webmproject.webp"),
        ns_string!("com.microsoft.bmp"),
        ns_string!("com.compuserve.gif"),
    ]
    .into_iter()
    .find(|kind| types.containsObject(kind))
}

fn capture_image(board: &NSPasteboard, kind: &NSString) -> Result<Option<Vec<u8>>> {
    let data = board
        .dataForType(kind)
        .context("读取 macOS 剪贴板图片失败")?;
    let limit = if kind == ns_string!("public.tiff") || kind == ns_string!("com.microsoft.bmp") {
        MAX_BITMAP_CAPTURE
    } else {
        MAX_IMAGE_BYTES
    };
    if data.is_empty() || data.len() > limit {
        return Ok(None);
    }
    let bytes = data.to_vec();
    if kind == ns_string!("public.png") {
        return Ok(Some(bytes));
    }
    Ok(image::to_png(&bytes).ok())
}

fn capture(board: &NSPasteboard, generation: isize, images: bool) -> Result<Option<Content>> {
    let Some(types) = board.types() else {
        return Ok(None);
    };
    if let Some(kind) = image_type(&types) {
        // Do not send an alternate text representation (often a URL) to the web bridge.
        if !images {
            return Ok(None);
        }
        return native_cache::image(generation as i64, || capture_image(board, kind));
    }
    let text = ns_string!("public.utf8-plain-text");
    if !types.containsObject(text) || types.containsObject(ns_string!("public.file-url")) {
        return Ok(None);
    }
    let value = board
        .stringForType(text)
        .context("读取 macOS 剪贴板文本失败")?;
    Ok((1..=MAX_TEXT_CAPTURE)
        .contains(&value.len())
        .then(|| value.to_string().into()))
}

pub fn read(images: bool) -> Result<Option<Content>> {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        let generation = board.changeCount();
        let value = capture(&board, generation, images)?;
        ensure!(
            generation == board.changeCount(),
            "读取期间 macOS 剪贴板内容已改变"
        );
        Ok(value)
    })
}

pub fn write_text(text: &str) -> Result<()> {
    ensure!(text.len() <= MAX_TEXT_CAPTURE, "剪贴板文本超过上限");
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        let value = NSString::from_str(text);
        board.clearContents();
        ensure!(
            board.setString_forType(&value, ns_string!("public.utf8-plain-text")),
            "写入 macOS 剪贴板文本失败"
        );
        Ok(())
    })
}

pub fn write_image(bytes: &[u8]) -> Result<()> {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        let data = NSData::with_bytes(bytes);
        board.clearContents();
        ensure!(
            board.setData_forType(Some(&data), ns_string!("public.png")),
            "写入 macOS 剪贴板图片失败"
        );
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_image_takes_priority_over_an_alternate_url_or_tiff() {
        autoreleasepool(|_| {
            let text = ns_string!("public.utf8-plain-text");
            let tiff = ns_string!("public.tiff");
            let png = ns_string!("public.png");
            assert_eq!(
                image_type(&NSArray::from_slice(&[text, tiff, png])),
                Some(png)
            );
            assert_eq!(image_type(&NSArray::from_slice(&[text, tiff])), Some(tiff));
            assert_eq!(image_type(&NSArray::from_slice(&[text])), None);
        });
    }
}
