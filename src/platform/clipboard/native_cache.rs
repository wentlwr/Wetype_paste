//! Windows and macOS expose a generation for the native clipboard. Decoding a
//! screenshot on every timer tick is expensive. Only reuse images while the
//! sync loop still has the corresponding bytes, or remember a rejected image.
use super::Content;
use anyhow::Result;
use std::sync::{Arc, Mutex, Weak};

struct Entry {
    generation: i64,
    bytes: Option<Weak<[u8]>>,
}

static LAST: Mutex<Option<Entry>> = Mutex::new(None);

pub(super) fn image(
    generation: i64,
    capture: impl FnOnce() -> Result<Option<Vec<u8>>>,
) -> Result<Option<Content>> {
    if generation != 0 {
        let cache = LAST.lock().unwrap();
        if let Some(entry) = cache
            .as_ref()
            .filter(|entry| entry.generation == generation)
        {
            match &entry.bytes {
                None => return Ok(None),
                Some(bytes) => {
                    if let Some(bytes) = bytes.upgrade() {
                        return Ok(Some(Content::Image(bytes)));
                    }
                }
            }
        }
    }
    let bytes = capture()?.map(Arc::from);
    *LAST.lock().unwrap() = Some(Entry {
        generation,
        bytes: bytes.as_ref().map(Arc::downgrade),
    });
    Ok(bytes.map(Content::Image))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_only_reuses_live_bytes_and_never_caches_errors() {
        let first = image(31, || Ok(Some(vec![1]))).unwrap();
        assert_eq!(first, image(31, || unreachable!()).unwrap());
        drop(first);
        assert!(image(31, || anyhow::bail!("unavailable")).is_err());
        let second = image(31, || Ok(Some(vec![2]))).unwrap();
        assert!(second.is_some());
        assert!(image(32, || Ok(None)).unwrap().is_none());
        assert!(image(32, || unreachable!()).unwrap().is_none());
        assert!(image(0, || Ok(None)).unwrap().is_none());
        assert!(image(0, || Ok(Some(vec![3]))).unwrap().is_some());
    }
}
