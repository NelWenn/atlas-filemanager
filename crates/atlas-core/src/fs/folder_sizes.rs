//! Recursive folder-size resolution for file listings.
//!
//! Tier 1 asks `atlas-search-service` (instant O(1) lookups backed by NTFS MFT
//! `$DATA` sizes + live USN Journal deltas when the elevated service is active).
//! Tier 2 computes any remaining directories on bounded background threads with
//! immediate cancellation and zero cloud-placeholder hydration.

use crate::search::service::WindowsServiceBackend;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// Resolve recursive byte sizes for `dirs`, emitting batches progressively via
/// `emit`. Directories in `cached_skip` still check the live MFT/USN service
/// (so cached entries update instantly when files changed) but skip the slower
/// fallback disk walk.
pub fn resolve_folder_sizes(
    dirs: &[PathBuf],
    cached_skip: &HashSet<PathBuf>,
    cancel: &Arc<AtomicBool>,
    mut emit: impl FnMut(Vec<(PathBuf, u64)>),
) {
    if dirs.is_empty() || cancel.load(Ordering::Relaxed) {
        return;
    }

    // Tier 1: instant lookup against the live MFT/USN ledger in atlas-search-service.
    let mut unresolved = Vec::new();
    let mut service_hits = Vec::new();
    match WindowsServiceBackend::new().folder_sizes(dirs) {
        Ok(sizes) if sizes.len() == dirs.len() => {
            for (dir, size) in dirs.iter().zip(sizes) {
                match size {
                    Some(bytes) => service_hits.push((dir.clone(), bytes)),
                    None if !cached_skip.contains(dir) => unresolved.push(dir.clone()),
                    None => {}
                }
            }
        }
        _ => {
            for dir in dirs {
                if !cached_skip.contains(dir) {
                    unresolved.push(dir.clone());
                }
            }
        }
    }

    if !service_hits.is_empty() && !cancel.load(Ordering::Relaxed) {
        emit(service_hits);
    }

    if unresolved.is_empty() || cancel.load(Ordering::Relaxed) {
        return;
    }

    // Tier 2: bounded parallel directory walk for non-NTFS, removable, Linux,
    // or unelevated/MSIX sessions where the MFT ledger isn't active.
    let worker_count = std::thread::available_parallelism()
        .map_or(2, |n| n.get().clamp(2, 4))
        .min(unresolved.len());

    if worker_count <= 1 {
        let mut batch = Vec::new();
        let mut last_flush = Instant::now();
        for dir in &unresolved {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Some(bytes) = walk_dir_size(dir, cancel) {
                batch.push((dir.clone(), bytes));
                if last_flush.elapsed() >= Duration::from_millis(50) || batch.len() >= 16 {
                    emit(std::mem::take(&mut batch));
                    last_flush = Instant::now();
                }
            }
        }
        if !batch.is_empty() && !cancel.load(Ordering::Relaxed) {
            emit(batch);
        }
        return;
    }

    let queue = Arc::new(unresolved);
    let next_idx = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = flume::unbounded::<(PathBuf, u64)>();

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let next_idx = Arc::clone(&next_idx);
        let cancel = Arc::clone(cancel);
        let tx = tx.clone();
        handles.push(std::thread::spawn(move || loop {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let idx = next_idx.fetch_add(1, Ordering::Relaxed);
            let Some(dir) = queue.get(idx) else {
                break;
            };
            if let Some(bytes) = walk_dir_size(dir, &cancel) {
                if tx.send((dir.clone(), bytes)).is_err() {
                    break;
                }
            }
        }));
    }
    drop(tx);

    let mut batch = Vec::new();
    let mut last_flush = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(item) => {
                batch.push(item);
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                if last_flush.elapsed() >= Duration::from_millis(40) || batch.len() >= 16 {
                    emit(std::mem::take(&mut batch));
                    last_flush = Instant::now();
                }
            }
            Err(flume::RecvTimeoutError::Timeout) => {
                if !batch.is_empty() {
                    emit(std::mem::take(&mut batch));
                    last_flush = Instant::now();
                }
            }
            Err(flume::RecvTimeoutError::Disconnected) => break,
        }
    }
    if !batch.is_empty() && !cancel.load(Ordering::Relaxed) {
        emit(batch);
    }
    for handle in handles {
        let _ = handle.join();
    }
}

/// Recursive byte total for one directory, `None` when cancelled.
pub fn walk_dir_size(root: &Path, cancel: &AtomicBool) -> Option<u64> {
    let mut total: u64 = 0;
    walk_dir(root, cancel, |bytes| total = total.saturating_add(bytes)).then_some(total)
}

/// Iterative, symlink-safe walk that gives `visit` the size of every item under
/// `root`, 0 for a folder. False when cancelled.
/// Never opens file contents, so cloud placeholders (OneDrive/iCloud) are never hydrated.
pub fn walk_dir(root: &Path, cancel: &AtomicBool, mut visit: impl FnMut(u64)) -> bool {
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    if fs::symlink_metadata(root).is_ok_and(|meta| is_link(&meta)) {
        return true;
    }

    let mut stack = vec![root.to_path_buf()];
    let mut visited: u32 = 0;

    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited = visited.wrapping_add(1);
            if visited & 0x7f == 0 && cancel.load(Ordering::Relaxed) {
                return false;
            }
            // Of the entry itself, never of what a link points to.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                visit(0);
                stack.push(entry.path());
            } else {
                visit(meta.len());
            }
        }
    }

    true
}

#[cfg(windows)]
fn is_link(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_dir_size_sums_nested_files_and_honors_cancel() {
        let root = std::env::temp_dir().join(format!(
            "atlas-folder-size-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let nested = root.join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("one.bin"), vec![0u8; 120]).unwrap();
        fs::write(nested.join("two.bin"), vec![1u8; 380]).unwrap();

        let cancel = AtomicBool::new(false);
        assert_eq!(walk_dir_size(&root, &cancel), Some(500));

        cancel.store(true, Ordering::Relaxed);
        assert_eq!(walk_dir_size(&root, &cancel), None);

        let _ = fs::remove_dir_all(&root);
    }
}
