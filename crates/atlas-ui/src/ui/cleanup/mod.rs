//! Space map and clean-up of one drive. The panel is a view of its own: what moves or
//! counts here redraws the panel alone, never the workspace behind it.
mod bubble_map_element;
mod clean;
#[cfg(feature = "ui-lab")]
pub mod diagnostic;
mod packing;
mod render;

use crate::app::App;
use crate::ui::humanize::{format_size, grouped};
use atlas_core::cleanup::{ScanJob, ScanMode};
use atlas_model::cleanup::{CleanupPlan, CleanupReport, DiskSnapshot, ScanStatus};
use bubble_map_element::{Cache, Node};
use clean::{CatState, Focus};
use gpui::{AppContext, Context, FocusHandle, SharedString, WeakEntity, Window};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// Between two layouts of a map that grows while the disk is read: slow enough to follow.
const LAYOUT_PACE: Duration = Duration::from_millis(700);
/// Discs of a map; the smaller entries are gathered in one more.
const MAX_DISCS: usize = 31;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Map,
    Cleanup,
}

#[derive(Clone)]
pub(super) struct Row {
    path: PathBuf,
    name: SharedString,
    size: SharedString,
    directory: bool,
    bytes: u64,
}

pub(crate) struct CleanupPanel {
    pub(crate) focus: FocusHandle,
    parent: WeakEntity<App>,
    volume: PathBuf,
    /// Name of the drive in the sidebar, then its total and free bytes.
    drive: SharedString,
    capacity: Option<(u64, u64)>,
    tab: Tab,
    error: Option<String>,

    // Space map
    current: PathBuf,
    generation: u64,
    job: Option<ScanJob>,
    snapshot: Arc<DiskSnapshot>,
    cancel_requested: bool,
    completed: VecDeque<(PathBuf, Arc<DiskSnapshot>)>,
    fast_requested: bool,
    /// Folder that the rows and the discs describe, and when they were laid out.
    shown: PathBuf,
    laid_out: Instant,
    revision: u64,
    rows: Arc<Vec<Row>>,
    map_nodes: Arc<Vec<Node>>,
    map_cache: Rc<RefCell<Cache>>,
    selected: Option<PathBuf>,
    /// Entry under the pointer, in the map or in the list: both point it out.
    hovered: Option<PathBuf>,
    cursor: usize,
    scroll: gpui::UniformListScrollHandle,
    list_only: bool,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    trashing: bool,

    // Clean-up
    cats: Vec<CatState>,
    cat_jobs: Vec<ScanJob>,
    cat_generation: u64,
    cat_pending: usize,
    /// Category whose files are listed.
    open_cat: Option<usize>,
    cat_scroll: gpui::UniformListScrollHandle,
    /// What the keyboard is on.
    at: Focus,
    preparing: bool,
    /// Plans waiting for the confirmation, one per folder to clean and part of it.
    plans: Vec<CleanupPlan>,
    execution: Option<Arc<AtomicBool>>,
    progress: (usize, usize),
    report: Option<CleanupReport>,
}

impl CleanupPanel {
    pub(crate) fn new(volume: PathBuf, parent: WeakEntity<App>, cx: &mut Context<Self>) -> Self {
        let mut panel = Self {
            focus: cx.focus_handle(),
            parent,
            current: volume.clone(),
            shown: volume.clone(),
            volume,
            drive: SharedString::default(),
            capacity: None,
            tab: Tab::Map,
            error: None,
            generation: 0,
            job: None,
            snapshot: Arc::new(DiskSnapshot::default()),
            cancel_requested: false,
            completed: VecDeque::new(),
            // NTFS volumes read the MFT by default; a refused UAC falls back to the parallel walk.
            fast_requested: cfg!(windows),
            laid_out: Instant::now(),
            revision: 0,
            rows: Arc::default(),
            map_nodes: Arc::default(),
            map_cache: Rc::default(),
            selected: None,
            hovered: None,
            cursor: 0,
            scroll: gpui::UniformListScrollHandle::new(),
            list_only: false,
            back: Vec::new(),
            forward: Vec::new(),
            trashing: false,
            cats: Vec::new(),
            cat_jobs: Vec::new(),
            cat_generation: 0,
            cat_pending: 0,
            open_cat: None,
            cat_scroll: gpui::UniformListScrollHandle::new(),
            at: Focus::default(),
            preparing: false,
            plans: Vec::new(),
            execution: None,
            progress: (0, 0),
            report: None,
        };
        panel.name_drive();
        panel.scan(cx);
        panel
    }

    fn name_drive(&mut self) {
        let drive = atlas_core::fs::mounts::list_drives()
            .into_iter()
            .find(|drive| drive.mount_point == self.volume);
        self.capacity = drive.as_ref().map(|d| (d.total_bytes, d.available_bytes));
        self.drive = drive.map_or_else(
            || self.volume.display().to_string().into(),
            |drive| crate::ui::humanize::drive_name(&drive).into(),
        );
    }

    /// Files are being deleted, or checked just before: nothing else may start.
    fn busy(&self) -> bool {
        self.execution.is_some() || self.preparing
    }

    /// Reads the disk again, or looks again for files to clean.
    fn scan(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if self.tab == Tab::Cleanup {
            self.discover(cx);
            return;
        }
        atlas_core::cleanup::invalidate_tree();
        self.completed.clear();
        self.scan_cached(false, cx);
    }

    fn scan_cached(&mut self, reuse: bool, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.generation += 1;
        self.cancel_requested = false;
        self.error = None;
        self.selected = None;
        self.hovered = None;
        self.cursor = 0;
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        let mode = if std::mem::take(&mut self.fast_requested) {
            ScanMode::FastFolder
        } else {
            ScanMode::Folder
        };
        let root = self.current.clone();
        if reuse && mode == ScanMode::Folder {
            // Navigation inside a finished scan is a lookup in the in-memory tree.
            let known =
                atlas_core::cleanup::cached_snapshot(&root, self.generation).or_else(|| {
                    let (_, snapshot) = self.completed.iter().find(|(path, _)| path == &root)?;
                    let mut snapshot = (**snapshot).clone();
                    snapshot.generation = self.generation;
                    Some(snapshot)
                });
            if let Some(snapshot) = known {
                self.snapshot = Arc::new(snapshot);
                self.job = None;
                self.rebuild();
                self.name_small_files(cx);
                cx.notify();
                return;
            }
        }
        self.snapshot = Arc::new(DiskSnapshot {
            generation: self.generation,
            root: root.clone(),
            ..Default::default()
        });
        let job = ScanJob::start(root, self.generation, mode);
        let receiver = job.receiver.clone();
        self.job = Some(job);
        self.rebuild();
        cx.spawn(async move |this, cx| {
            while let Ok(snapshot) = receiver.recv_async().await {
                let terminal = snapshot.status.terminal();
                if this
                    .update(cx, |panel, cx| panel.receive(snapshot, cx))
                    .is_err()
                    || terminal
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn receive(&mut self, snapshot: DiskSnapshot, cx: &mut Context<Self>) {
        if snapshot.generation != self.generation {
            return;
        }
        self.capacity = snapshot.capacity.or(self.capacity);
        self.snapshot = Arc::new(snapshot);
        if self.snapshot.status.terminal() {
            self.cancel_requested = false;
        }
        if matches!(
            self.snapshot.status,
            ScanStatus::Complete | ScanStatus::Partial
        ) {
            let root = self.snapshot.root.clone();
            self.completed.retain(|(path, _)| path != &root);
            self.completed.push_back((root, self.snapshot.clone()));
            if self.completed.len() > 8 {
                self.completed.pop_front();
            }
        }
        self.rebuild();
        self.name_small_files(cx);
        cx.notify();
    }

    /// The scan only keeps the sum of the small files of a folder: their names are read when
    /// that folder is looked at.
    fn name_small_files(&self, cx: &mut Context<Self>) {
        if self.snapshot.other_bytes == 0 || !self.snapshot.status.terminal() {
            return;
        }
        let (root, generation) = (self.snapshot.root.clone(), self.generation);
        let files = cx
            .background_executor()
            .spawn(async move { atlas_core::cleanup::small_files(&root) });
        cx.spawn(async move |this, cx| {
            let files = files.await;
            let _ = this.update(cx, |panel, cx| {
                if files.is_empty() || panel.generation != generation {
                    return;
                }
                let mut snapshot = (*panel.snapshot).clone();
                snapshot.other_bytes = 0;
                snapshot.entries.extend(files);
                snapshot
                    .entries
                    .sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
                panel.snapshot = Arc::new(snapshot);
                panel.rebuild();
                cx.notify();
            });
        })
        .detach();
    }

    /// Rows and discs of what is known of the current folder. While the disk is read its
    /// sizes keep growing: they are laid out again now and then, and never under the pointer.
    fn rebuild(&mut self) {
        let growing = self.shown == self.snapshot.root && !self.snapshot.status.terminal();
        let wait = self.snapshot.entries.is_empty()
            || self.hovered.is_some()
            || self.laid_out.elapsed() < LAYOUT_PACE;
        if growing && wait && !self.rows.is_empty() {
            return;
        }
        self.laid_out = Instant::now();
        let moved = self.shown != self.snapshot.root;
        self.shown.clone_from(&self.snapshot.root);
        self.rows = Arc::new(
            self.snapshot
                .entries
                .iter()
                .map(|entry| Row {
                    path: entry.path.clone(),
                    name: file_name(&entry.path),
                    size: format_size(entry.bytes).into(),
                    directory: entry.directory,
                    bytes: entry.bytes,
                })
                .collect(),
        );
        self.cursor = self
            .selected
            .as_ref()
            .and_then(|path| self.rows.iter().position(|row| &row.path == path))
            .unwrap_or_else(|| self.cursor.min(self.rows.len().saturating_sub(1)));
        let nodes = discs(&self.rows, self.snapshot.bytes);
        if moved || *self.map_nodes != nodes {
            self.map_nodes = Arc::new(nodes);
            self.revision += 1;
        }
    }

    fn switch(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.busy() || self.tab == tab {
            return;
        }
        self.tab = tab;
        self.plans.clear();
        self.error = None;
        self.hovered = None;
        // What was found stays, with what the user unticked, until a clean-up changes it.
        if tab == Tab::Cleanup && (self.report.take().is_some() || self.cat_generation == 0) {
            self.discover(cx);
        }
        cx.notify();
    }

    fn navigate(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.starts_with(&self.volume) || self.busy() {
            return;
        }
        if path != self.current {
            let left = std::mem::replace(&mut self.current, path);
            self.back.push(left);
            self.forward.clear();
        }
        self.arrive(cx);
    }

    /// Shows the current folder, with the one just left still selected when it is inside.
    fn arrive(&mut self, cx: &mut Context<Self>) {
        self.tab = Tab::Map;
        let left = self.shown.clone();
        self.scan_cached(true, cx);
        if let Some(inside) = child_towards(&self.current, &left) {
            if let Some(row) = self.rows.iter().position(|row| row.path == inside) {
                self.select(row);
            }
        }
    }

    fn select(&mut self, row: usize) {
        let Some(found) = self.rows.get(row) else {
            return;
        };
        self.cursor = row;
        self.selected = Some(found.path.clone());
        self.scroll
            .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
    }

    fn hover(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.hovered != path {
            self.hovered = path;
            cx.notify();
        }
    }

    /// Alt+Left/Right and the mouse side buttons walk the visited folders.
    fn go_history(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        // Back leaves the confirmation, then the open category, like Escape.
        if !self.plans.is_empty() {
            if backwards {
                self.plans.clear();
                cx.notify();
            }
            return;
        }
        if self.tab == Tab::Cleanup {
            if backwards && self.open_cat.take().is_none() {
                self.switch(Tab::Map, cx);
            }
            cx.notify();
            return;
        }
        let target = if backwards {
            self.back.pop()
        } else {
            self.forward.pop()
        };
        let Some(target) = target else {
            return;
        };
        let from = std::mem::replace(&mut self.current, target);
        if backwards {
            self.forward.push(from);
        } else {
            self.back.push(from);
        }
        self.arrive(cx);
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        if self.current != self.volume {
            if let Some(parent) = self.current.parent() {
                self.navigate(parent.to_owned(), cx);
            }
        }
    }

    /// One click enters a folder or selects a file. What follows in a double click falls on
    /// the folder just entered, so it counts for nothing.
    fn map_click(&mut self, path: Option<PathBuf>, clicks: usize, cx: &mut Context<Self>) {
        if clicks > 1 {
            return;
        }
        match path {
            // The small entries have no disc of their own: the list has them all.
            Some(path) if path.as_os_str().is_empty() => self.list_only = true,
            Some(path) => match self.rows.iter().position(|row| row.path == path) {
                Some(row) if self.rows[row].directory => self.navigate(path, cx),
                Some(row) => self.select(row),
                None => {}
            },
            None => self.selected = None,
        }
        cx.notify();
    }

    fn trash_selected(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        if self.busy() || self.trashing {
            return;
        }
        self.trashing = true;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { atlas_core::cleanup::move_to_trash(&target) })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.trashing = false;
                match result {
                    Ok(()) => {
                        panel.selected = None;
                        panel.completed.clear();
                        // A scan that began since then tells its own results.
                        if panel.snapshot.status.terminal() {
                            panel.forget(&path, cx);
                        }
                    }
                    Err(error) => {
                        let error = error.to_string();
                        panel.error = Some(if error.starts_with("cleanup_") {
                            error
                        } else {
                            tracing::warn!(?path, %error, "not moved to the bin");
                            let name = crate::ui::humanize::folder_name(&path);
                            rust_i18n::t!("cleanup_trash_failed", name = name).into_owned()
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows the current folder again without an entry that was just deleted.
    fn forget(&mut self, path: &Path, cx: &mut Context<Self>) {
        // The names being read may still hold it.
        self.generation += 1;
        let known = atlas_core::cleanup::cached_snapshot(&self.current, self.generation);
        self.snapshot = Arc::new(known.unwrap_or_else(|| {
            // A scan that was stopped left no tree to ask.
            let mut left = (*self.snapshot).clone();
            left.entries.retain(|entry| entry.path != path);
            let gone = self
                .snapshot
                .entries
                .iter()
                .find(|entry| entry.path == path);
            left.bytes = left
                .bytes
                .saturating_sub(gone.map_or(0, |entry| entry.bytes));
            left
        }));
        self.rebuild();
        self.name_small_files(cx);
    }

    /// Selects an entry in its own folder, in the pane behind, and closes the panel.
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        let Some(folder) = selected.parent().map(Path::to_owned) else {
            return;
        };
        self.tell_app(window, cx, move |app, _, cx| {
            let tile = app.state.focused_tile;
            app.pending_select = Some((tile, selected));
            app.navigate(tile, folder);
            cx.notify();
        });
        self.close(window, cx);
    }

    /// Escape handling that does not touch `App`: true when the panel may be dismissed now.
    pub(crate) fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.plans.is_empty() {
            self.plans.clear();
        } else if let Some(cancel) = &self.execution {
            // Never hides a deletion before its real result.
            cancel.store(true, Ordering::Release);
        } else if self.preparing {
            return false;
        } else if self.tab == Tab::Cleanup && self.open_cat.is_some() {
            self.open_cat = None;
        } else {
            if let Some(job) = &self.job {
                job.cancel();
            }
            return true;
        }
        cx.notify();
        false
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cat = None;
        if !self.escape(cx) {
            return;
        }
        self.tell_app(window, cx, |app, window, cx| {
            app.cleanup_panel = None;
            window.focus(&app.focus_handle, cx);
            cx.notify();
        });
    }

    /// A key reaches the panel through `App`, which cannot be touched again until it is done.
    fn tell_app(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut App, &mut Window, &mut Context<App>) + 'static,
    ) {
        let app = self.parent.clone();
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| change(app, window, cx));
        });
    }
}

impl Drop for CleanupPanel {
    fn drop(&mut self) {
        atlas_core::cleanup::release_analysis_cache();
        if let Some(cancel) = &self.execution {
            cancel.store(true, Ordering::Release);
        }
    }
}

/// The largest entries of a folder, then one disc for all that is left.
fn discs(rows: &[Row], total: u64) -> Vec<Node> {
    let mut nodes: Vec<_> = rows
        .iter()
        .filter(|row| row.bytes > 0 && row.bytes as f64 / total.max(1) as f64 >= 0.003)
        .take(MAX_DISCS)
        .map(|row| Node {
            path: row.path.clone(),
            name: row.name.clone(),
            size: row.size.clone(),
            share: share(row.bytes, total),
            bytes: row.bytes,
            directory: row.directory,
        })
        .collect();
    let named: u64 = nodes.iter().map(|node| node.bytes).sum();
    let other = total.saturating_sub(named);
    if other > 0 {
        nodes.push(Node {
            path: PathBuf::new(),
            name: tr("cleanup_other").into(),
            size: format_size(other).into(),
            share: share(other, total),
            bytes: other,
            directory: false,
        });
    }
    nodes.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    nodes
}

/// "50 %", or "< 1 %": how much of its folder an entry takes.
fn share(bytes: u64, total: u64) -> SharedString {
    let percent = (bytes as f64 * 100. / total.max(1) as f64).round() as u64;
    let text = rust_i18n::t!("convert_percent", value = percent.max(1));
    if percent == 0 {
        format!("<\u{a0}{text}").into()
    } else {
        text.into_owned().into()
    }
}

/// The entry of `folder` on the way to `inside`, if `inside` is below it.
fn child_towards(folder: &Path, inside: &Path) -> Option<PathBuf> {
    let below = inside.strip_prefix(folder).ok()?.components().next()?;
    Some(folder.join(below))
}

fn file_name(path: &Path) -> SharedString {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
        .into()
}

fn tr(key: &str) -> String {
    rust_i18n::t!(key).into_owned()
}

/// "1 fichier", "324 812 fichiers", from the keys `<key>_one` and `<key>_other`.
fn counted(key: &str, count: u64) -> String {
    let one = count == 1 || (count == 0 && rust_i18n::locale().starts_with("fr"));
    let key = format!("{key}_{}", if one { "one" } else { "other" });
    rust_i18n::t!(key.as_str(), count = grouped(count)).into_owned()
}

/// "941 sur 942 fichiers", or just "942 fichiers" when they are all there.
fn files_of(some: usize, all: usize) -> String {
    let files = counted("cleanup_files", all as u64);
    if some == all {
        return files;
    }
    rust_i18n::t!(
        "cleanup_some_files",
        chosen = grouped(some as u64),
        files = files
    )
    .into_owned()
}

fn user_error(error: &str) -> String {
    if error.starts_with("cleanup_") {
        tr(error)
    } else {
        error.to_owned()
    }
}

impl App {
    pub(crate) fn open_disk_cleanup(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !atlas_core::cleanup::is_drive_root(&path) {
            return;
        }
        if let Some(panel) = &self.cleanup_panel {
            // Keep an active execution visible; the volume cannot be switched under it.
            if panel.read(cx).volume == path || panel.read(cx).execution.is_some() {
                cx.notify();
                return;
            }
        }
        let parent = cx.entity().downgrade();
        self.cleanup_panel = Some(cx.new(|cx| CleanupPanel::new(path, parent, cx)));
        cx.notify();
    }

    pub(crate) fn render_disk_cleanup(&mut self, _cx: &mut Context<Self>) -> gpui::AnyElement {
        use gpui::IntoElement as _;
        match &self.cleanup_panel {
            Some(panel) => gpui::deferred(panel.clone()).into_any_element(),
            None => gpui::Empty.into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, bytes: u64) -> Row {
        Row {
            path: PathBuf::from("/disk").join(name),
            name: name.to_owned().into(),
            size: SharedString::default(),
            directory: true,
            bytes,
        }
    }

    #[test]
    fn discs_and_the_rest_add_up_to_the_folder() {
        let rows: Vec<_> = (0..40u64)
            .map(|i| row(&format!("d{i}"), 1_000 - i))
            .chain([row("dust", 1), row("empty", 0)])
            .collect();
        let total = rows.iter().map(|row| row.bytes).sum::<u64>() + 500;
        let nodes = discs(&rows, total);
        assert_eq!(nodes.len(), MAX_DISCS + 1);
        assert_eq!(nodes.iter().map(|node| node.bytes).sum::<u64>(), total);
        // Only the disc of the small entries has no path, and it is not an entry to open.
        let rest: Vec<_> = nodes
            .iter()
            .filter(|n| n.path.as_os_str().is_empty())
            .collect();
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn a_folder_leads_to_what_is_below_it_only() {
        let at = |folder: &str, inside: &str| child_towards(Path::new(folder), Path::new(inside));
        assert_eq!(at("/a", "/a/b/c"), Some(PathBuf::from("/a/b")));
        assert_eq!(at("/a", "/a"), None);
        assert_eq!(at("/a/b", "/a"), None);
        assert_eq!(at("/a", "/ab"), None);
    }
}
