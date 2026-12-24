//! Byte-budgeted LRU. Reads promote entries, including reads from canvas paint.
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::thumbs::ThumbState;

/// Pictures that leave the graphics memory together: what may still show them is drawn again.
const RELEASED: usize = 32;

pub(crate) struct ThumbnailCache {
    inner: RefCell<Cache<ThumbState>>,
}

struct Cache<V> {
    entries: lru::LruCache<PathBuf, (V, usize)>,
    bytes: usize,
    budget: usize,
    gone: Vec<V>,
}

impl<V> Cache<V> {
    fn new(budget: usize) -> Self {
        Self {
            entries: lru::LruCache::unbounded(),
            bytes: 0,
            budget,
            gone: Vec::new(),
        }
    }

    fn insert(&mut self, key: PathBuf, value: V, bytes: usize) {
        self.remove(&key);
        // An image larger than the entire budget must not flush the hot cache.
        if bytes > self.budget {
            return;
        }
        while self.bytes.saturating_add(bytes) > self.budget {
            let Some((_, (evicted, size))) = self.entries.pop_lru() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(size);
            self.gone.push(evicted);
        }
        self.bytes += bytes;
        self.entries.put(key, (value, bytes));
    }

    fn remove(&mut self, key: &Path) {
        if let Some((value, bytes)) = self.entries.pop(key) {
            self.bytes = self.bytes.saturating_sub(bytes);
            self.gone.push(value);
        }
    }

    fn clear(&mut self) {
        while let Some((_, (value, _))) = self.entries.pop_lru() {
            self.gone.push(value);
        }
        self.bytes = 0;
    }
}

impl ThumbnailCache {
    pub(crate) fn new(megabytes: usize) -> Self {
        Self {
            inner: RefCell::new(Cache::new(megabytes.clamp(1, 4096) * 1024 * 1024)),
        }
    }

    pub(crate) fn contains_key(&self, path: &Path) -> bool {
        self.inner.borrow_mut().entries.get(path).is_some()
    }

    pub(crate) fn get(&self, path: &Path) -> Option<ThumbState> {
        self.inner
            .borrow_mut()
            .entries
            .get(path)
            .map(|(value, _)| value.clone())
    }

    pub(crate) fn insert(&self, path: PathBuf, state: ThumbState) {
        let bytes = match &state {
            ThumbState::Ready(image) => {
                let size = image.size(0);
                (u32::from(size.width) as usize)
                    .saturating_mul(u32::from(size.height) as usize)
                    .saturating_mul(4)
            }
            _ => 0,
        };
        // Charge keys and failed/loading sentinels too, to bound non-image entries.
        let cost = bytes
            .saturating_add(path.as_os_str().len().saturating_mul(2))
            .saturating_add(128);
        self.inner.borrow_mut().insert(path, state, cost);
    }

    pub(crate) fn remove(&self, path: &Path) {
        self.inner.borrow_mut().remove(path);
    }

    pub(crate) fn clear(&self) {
        self.inner.borrow_mut().clear();
    }

    /// The pictures it no longer holds, once there are enough of them. The renderer keeps
    /// each one it was given until told otherwise.
    pub(crate) fn take_gone(&self) -> Vec<Arc<gpui::RenderImage>> {
        let gone = &mut self.inner.borrow_mut().gone;
        gone.retain(|state| matches!(state, ThumbState::Ready(_)));
        if gone.len() < RELEASED {
            return Vec::new();
        }
        let ready = |state| match state {
            ThumbState::Ready(image) => Some(image),
            _ => None,
        };
        gone.drain(..).filter_map(ready).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Cache;

    #[test]
    fn evicts_cold_entries_by_bytes_and_preserves_promoted_entries() {
        let mut cache = Cache::new(10);
        cache.insert("a".into(), 1, 4);
        cache.insert("b".into(), 2, 4);
        cache.entries.get(std::path::Path::new("a"));
        cache.insert("c".into(), 3, 5);
        assert!(cache.entries.contains(std::path::Path::new("a")));
        assert!(!cache.entries.contains(std::path::Path::new("b")));
        assert_eq!((cache.bytes, &cache.gone), (9, &vec![2]));
        cache.insert("oversized".into(), 4, 11);
        assert_eq!(cache.entries.len(), 2);
        cache.insert("a".into(), 5, 2);
        assert_eq!((cache.bytes, &cache.gone), (7, &vec![2, 1]));
        cache.clear();
        assert_eq!((cache.bytes, cache.gone.len()), (0, 4));
    }
}
