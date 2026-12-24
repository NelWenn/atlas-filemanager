//! Items per folder, counted off the UI thread and shown beside the folder's name.

use super::App;
use atlas_model::app_state::BgResult;
use atlas_model::tab::LoadState;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// A count is trusted this long, then the folder's change date is checked again.
const FRESH: Duration = Duration::from_secs(8);

struct Count {
    items: Option<u32>,
    modified: Option<SystemTime>,
    checked: Instant,
}

#[derive(Default)]
pub(crate) struct FolderCounts {
    known: HashMap<PathBuf, Count>,
    with_hidden: bool,
    /// When the running batch started. One at a time, so a sleeping or unplugged disk holds
    /// up a single worker.
    busy: Option<Instant>,
    /// Something on the disk has just moved: older counts are checked again at once.
    changed: Option<Instant>,
    /// Folders were asked for during the current batch: the next draw asks again.
    missed: bool,
}

/// `\\server\share` and the like: never touched just to draw a row.
pub(crate) fn is_network_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    (s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))
        || s.starts_with(r"\\?\UNC\")
        || s.starts_with("//")
}

/// macOS asks the user before an app reads these; only a real visit should do that.
fn asks_permission(path: &Path) -> bool {
    cfg!(target_os = "macos")
        && [
            dirs::desktop_dir(),
            dirs::document_dir(),
            dirs::download_dir(),
        ]
        .iter()
        .flatten()
        .any(|dir| dir == path)
}

impl App {
    /// Items in `path`: exact for the folder on screen, the last count elsewhere.
    pub(crate) fn folder_items(&self, path: &Path) -> Option<u32> {
        let pane = self.state.focused_tile;
        if self
            .tab_data_for(pane)
            .is_some_and(|tab| tab.location.fs_dir() == Some(path))
        {
            if let Some(state) = self.state.tab_states.get(&pane) {
                if matches!(state.load_state, LoadState::Loaded) && !state.search.active {
                    return u32::try_from(state.entries.len()).ok();
                }
            }
        }
        self.folder_counts.known.get(path)?.items
    }

    /// Asks for the counts of folders on screen. Fresh ones cost nothing.
    pub(crate) fn count_folders(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let with_hidden = self.state.settings.show_hidden;
        let counts = &mut self.folder_counts;
        if counts.with_hidden != with_hidden {
            counts.known.clear();
            counts.with_hidden = with_hidden;
        }
        let stale: Vec<_> = paths
            .into_iter()
            .filter(|path| !is_network_path(path))
            .filter_map(|path| match counts.known.get(&path) {
                Some(count)
                    if count.checked.elapsed() < FRESH && Some(count.checked) >= counts.changed =>
                {
                    None
                }
                Some(count) => Some((path, count.modified, count.items)),
                None if asks_permission(&path) => None,
                None => Some((path, None, None)),
            })
            .collect();
        if stale.is_empty() {
            return;
        }
        if counts.busy.is_some() {
            counts.missed = true;
            return;
        }
        counts.busy = Some(Instant::now());
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let counted = stale
                .into_iter()
                .map(|(path, seen, items)| {
                    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                    let items = if modified.is_some() && modified == seen {
                        items
                    } else {
                        atlas_core::fs::list::count_items(&path, with_hidden)
                    };
                    (path, modified, items)
                })
                .collect();
            let _ = tx.send(BgResult::FolderCounts(counted));
        });
    }

    /// Stores a finished batch. True when something on screen may read differently.
    pub(crate) fn store_folder_counts(
        &mut self,
        counted: Vec<(PathBuf, Option<SystemTime>, Option<u32>)>,
    ) -> bool {
        let counts = &mut self.folder_counts;
        let checked = counts.busy.take().unwrap_or_else(Instant::now);
        let mut changed = std::mem::take(&mut counts.missed);
        if counts.known.len() > 20_000 {
            counts.known.clear();
        }
        for (path, modified, items) in counted {
            let before = counts.known.insert(
                path,
                Count {
                    items,
                    modified,
                    checked,
                },
            );
            changed |= before.and_then(|count| count.items) != items;
        }
        changed
    }

    /// A folder has just been listed: its count is known for free. It was read because it is
    /// new on screen or because something moved, maybe into a folder next to it.
    pub(crate) fn note_folder_items(&mut self, path: PathBuf, items: usize) {
        self.folder_counts.changed = Some(Instant::now());
        self.folder_counts.known.insert(
            path,
            Count {
                items: u32::try_from(items).ok(),
                modified: None,
                checked: Instant::now(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::is_network_path;
    use std::path::Path;

    #[test]
    fn only_shares_count_as_network_paths() {
        for share in [r"\\nas\photos", r"\\?\UNC\nas\photos", "//nas/photos"] {
            assert!(is_network_path(Path::new(share)), "{share}");
        }
        for local in [r"C:\Users", r"\\?\C:\Users", r"\\.\PhysicalDrive0", "/home"] {
            assert!(!is_network_path(Path::new(local)), "{local}");
        }
    }
}
