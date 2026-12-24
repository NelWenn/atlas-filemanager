//! The right-click menu of files, folders and empty space: Atlas's own commands, those of
//! the extensions and, on Windows, what the shell adds (enumerated by [`crate::shell_menu`]).
//!
//! This file holds what the rows are and what they do. [`render`] places the panels, follows
//! the pointer and the keyboard, and draws.

#[cfg(windows)]
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use atlas_core::fs::desktop_apps::DesktopApp;
use atlas_model::ext_model::CommandRef;
use atlas_model::file_entry::{SortColumn, SortDir};
use atlas_model::location::Location;
use atlas_model::settings::ViewMode;
use atlas_model::tag_cache::TagId;

use gpui::{
    Context, Entity, FocusHandle, Focusable as _, Pixels, Point, RenderImage, SharedString, Size,
    Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::kbd::Kbd;

use crate::app::App;
use crate::input::action::Action;
use crate::ui::icons::AtlasIcon;

#[cfg(feature = "ui-lab")]
pub mod diagnostic;
mod render;

/// One native shell entry, ready for rendering (icon already a GPU texture).
#[derive(Clone)]
pub(crate) struct UiNativeItem {
    pub id: u32,
    pub title: String,
    pub verb: Option<String>,
    pub icon: Option<Arc<RenderImage>>,
    pub kind: UiItemKind,
    pub disabled: bool,
}

// Shell command ids are bounded; the top of the range names the submenus of our own.
const OPEN_WITH_GROUP: u32 = u32::MAX;
const VIEW_GROUP: u32 = u32::MAX - 1;
#[cfg(windows)]
const NEW_GROUP: u32 = u32::MAX - 2;
const PASTE_AS_GROUP: u32 = u32::MAX - 3;
const TAGS_GROUP: u32 = u32::MAX - 4;
/// "Sort by" in the background menu, for every view (#88).
const SORT_GROUP: u32 = u32::MAX - 5;
const QUICK_GROUP: u32 = u32::MAX - 6;
/// Everything the Windows shell adds.
const MORE_GROUP: u32 = u32::MAX - 7;
const DEFAULT_APP_GROUP: u32 = u32::MAX - 8;

/// How many of the profile's tags fit in the row of dots.
const DOTS: usize = 7;

fn native_open_with(item: &UiNativeItem) -> bool {
    if item
        .verb
        .as_deref()
        .is_some_and(|verb| verb.eq_ignore_ascii_case("openwith"))
    {
        return true;
    }
    let label = item
        .title
        .replace('&', "")
        .trim()
        .trim_end_matches(['.', '…'])
        .to_lowercase();
    ["open with", "abrir con", "ouvrir avec"]
        .iter()
        .any(|prefix| label == *prefix || label.starts_with(&format!("{prefix} ")))
}

#[derive(Clone)]
pub(crate) enum UiItemKind {
    Normal,
    Separator,
    Submenu { children: Option<Vec<UiNativeItem>> },
}

/// Last-known native items per selection kind, so the menu opens instantly with
/// the previous result while the real (slow) shell build refreshes it.
#[cfg(windows)]
#[derive(Default)]
pub(crate) struct NativeMenuCache {
    items: HashMap<String, Vec<UiNativeItem>>,
    /// Leaf clicked while the list was still a cached guess: `(menu_id, title,
    /// screen_pt)`. Invoked by title once the real `Built` arrives.
    pending: Option<(u64, String, (i32, i32))>,
}

#[cfg(windows)]
const NATIVE_CACHE_MAX: usize = 64;

fn is_unc_network_path(path: &std::path::Path) -> bool {
    let s = path.to_string_lossy();
    (s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))
        || s.starts_with(r"\\?\UNC\")
        || s.starts_with("//")
}

/// UNC/NAS directory classification that does not guess from the local file-extension
/// rule: UNC names are share-relative and may contain dots without being files (e.g.
/// `Build.v2`). Only targets whose final component has no file-name portion are decided
/// without metadata; anything else awaits the off-UI-thread resolution.
fn unc_network_path_is_dir(path: &std::path::Path) -> bool {
    path.file_name()
        .map(|name| !name.to_string_lossy().contains('.'))
        .unwrap_or(true)
}

/// Cache key for a selection: one token per path (`dir` or `.ext`), sorted.
/// `None` for huge selections or network paths (avoids blocking UI-thread stats).
#[cfg(windows)]
fn native_cache_key(
    paths: &[PathBuf],
    background: bool,
    is_dir_fn: impl Fn(&std::path::Path) -> bool,
) -> Option<String> {
    if background {
        return Some("bg".into());
    }
    if paths.is_empty() || paths.len() > 16 {
        return None;
    }
    let mut kinds: Vec<String> = paths
        .iter()
        .map(|p| {
            if is_dir_fn(p) {
                "dir".to_string()
            } else {
                p.extension()
                    .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                    .unwrap_or_default()
            }
        })
        .collect();
    kinds.sort();
    kinds.dedup();
    Some(format!("sel|{}", kinds.join(",")))
}

/// State for the open right-click menu. `None` on `App` when closed.
// reason: part of it only serves the Windows shell worker.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct CtxMenuState {
    /// Monotonic id; stale `Built` events from a prior open are ignored.
    pub menu_id: u64,
    /// Focused from the start, so the first character typed filters; shown from then on.
    pub input: Entity<InputState>,
    _input_sub: Subscription,
    /// Where the menu was asked for, in window-logical pixels.
    pub anchor: Point<Pixels>,
    /// Physical screen pixels for the native `InvokeCommand` (`ptInvoke`).
    pub screen_pt: (i32, i32),
    pub paths: Vec<PathBuf>,
    pub native: Vec<UiNativeItem>,
    /// The shell has not answered yet.
    pub loading: bool,
    /// `native` is a cached guess from a previous open: command ids are not valid
    /// until the real `Built` replaces it.
    pub stale: bool,
    /// Key under which the real result is cached (Windows).
    pub cache_key: Option<String>,
    /// Opened on empty space, not on a selection.
    pub background: bool,
    /// Extension commands that apply to the current selection (prefix `ext.`).
    pub ext_cmds: Vec<CommandRef>,
    /// Associated system desktop applications for "Open with".
    pub desktop_apps: Vec<DesktopApp>,
    /// Cached Windows `ShellNew` templates for the background "New" submenu.
    #[cfg(windows)]
    pub shell_new_templates: Vec<atlas_win_space::shell_new::ShellNewTemplate>,
    /// Whether "Open with" and "More options" have a row. Settled when the menu opens: shell
    /// items that arrive late fill those submenus, they never push a row from under the pointer.
    open_with: bool,
    more: bool,
    /// Size of the window the panels were placed in.
    view: Size<Pixels>,
    /// Open panels, the menu itself first.
    levels: Vec<render::CtxLevel>,
    /// Panel that holds the highlight.
    active: usize,
    pointer: render::CtxPointer,
}

/// Atlas's own commands, run against the selection by [`App::run_ctx_atlas`].
#[derive(Clone, Copy, PartialEq)]
enum AtlasCmd {
    DiskCleanup,
    #[cfg(windows)]
    EjectDrive,
    #[cfg(windows)]
    FormatDrive,
    ProtectFolder,
    UnlockFolder,
    SetFolderIcon,
    ResetFolderIcon,
    ExtractHere,
    ExtractToFolder,
    ExtractTo,
    Convert,
    Compress,
    Open,
    Rename,
    Copy,
    Cut,
    Paste,
    #[cfg(any(windows, target_os = "linux"))]
    PasteShortcut,
    PasteSymlink,
    Trash,
    DeletePerm,
    Restore,
    Properties,
    NewFolder,
    NewFile,
    OpenTerminal,
    Refresh,
    SelectAll,
}

impl AtlasCmd {
    fn label(self) -> String {
        match self {
            Self::DiskCleanup => rust_i18n::t!("cleanup_open").to_string(),
            #[cfg(windows)]
            Self::EjectDrive => rust_i18n::t!("ctx_eject_drive").to_string(),
            #[cfg(windows)]
            Self::FormatDrive => rust_i18n::t!("ctx_format_drive").to_string(),
            Self::ProtectFolder => rust_i18n::t!("vault_context_protect").to_string(),
            Self::UnlockFolder => rust_i18n::t!("vault_context_unlock").to_string(),
            Self::SetFolderIcon => rust_i18n::t!("ctx_set_folder_icon").to_string(),
            Self::ResetFolderIcon => rust_i18n::t!("ctx_reset_folder_icon").to_string(),
            Self::ExtractHere => rust_i18n::t!("ctx_extract_here").to_string(),
            Self::ExtractToFolder => rust_i18n::t!("ctx_extract_to_folders").to_string(),
            Self::ExtractTo => rust_i18n::t!("ctx_extract_to").to_string(),
            Self::Convert => rust_i18n::t!("ctx_convert").to_string(),
            Self::Compress => rust_i18n::t!("cmd_files_compress_title").to_string(),
            Self::Open => rust_i18n::t!("root_open").to_string(),
            Self::Rename => rust_i18n::t!("root_rename").to_string(),
            Self::Copy => rust_i18n::t!("root_copy").to_string(),
            Self::NewFolder => rust_i18n::t!("root_new_folder").to_string(),
            Self::NewFile => rust_i18n::t!("root_new_file").to_string(),
            Self::OpenTerminal => rust_i18n::t!("cmd_files_open_terminal_title").to_string(),
            Self::Refresh => rust_i18n::t!("cmd_nav_refresh_title").to_string(),
            Self::SelectAll => rust_i18n::t!("root_select_all").to_string(),
            Self::Cut => rust_i18n::t!("root_cut").to_string(),
            Self::Paste => rust_i18n::t!("root_paste").to_string(),
            #[cfg(any(windows, target_os = "linux"))]
            Self::PasteShortcut => rust_i18n::t!("cmd_paste_shortcut_title").to_string(),
            Self::PasteSymlink => rust_i18n::t!("cmd_paste_symlink_title").to_string(),
            Self::Trash => rust_i18n::t!("root_move_to_trash").to_string(),
            Self::DeletePerm => rust_i18n::t!("root_delete_permanently").to_string(),
            Self::Restore => rust_i18n::t!("root_restore").to_string(),
            Self::Properties => rust_i18n::t!("root_properties").to_string(),
        }
    }
    fn glyph(self) -> AtlasIcon {
        match self {
            Self::DiskCleanup => AtlasIcon::Sparkle,
            #[cfg(windows)]
            Self::EjectDrive => AtlasIcon::Usb,
            #[cfg(windows)]
            Self::FormatDrive => AtlasIcon::HardDrive,
            Self::ProtectFolder | Self::UnlockFolder => AtlasIcon::Lock,
            Self::SetFolderIcon => AtlasIcon::Image,
            Self::ResetFolderIcon | Self::Restore => AtlasIcon::ArrowCounterClockwise,
            Self::ExtractHere => AtlasIcon::TrayArrowDown,
            Self::ExtractToFolder | Self::ExtractTo => AtlasIcon::FolderOpen,
            Self::Convert => AtlasIcon::ArrowsLeftRight,
            Self::Compress => AtlasIcon::FileZip,
            Self::Open => AtlasIcon::ArrowUpRight,
            Self::Rename => AtlasIcon::PencilSimple,
            Self::Copy => AtlasIcon::Copy,
            Self::Cut => AtlasIcon::Scissors,
            Self::Paste | Self::PasteSymlink => AtlasIcon::Clipboard,
            #[cfg(any(windows, target_os = "linux"))]
            Self::PasteShortcut => AtlasIcon::Clipboard,
            Self::Trash => AtlasIcon::Trash,
            Self::DeletePerm => AtlasIcon::X,
            Self::Properties => AtlasIcon::Info,
            Self::NewFolder => AtlasIcon::Folder,
            Self::NewFile => AtlasIcon::File,
            Self::OpenTerminal => AtlasIcon::TerminalWindow,
            Self::Refresh => AtlasIcon::ArrowClockwise,
            Self::SelectAll => AtlasIcon::SelectionAll,
        }
    }

    fn command_id(self) -> &'static str {
        match self {
            Self::DiskCleanup => "disk.cleanup",
            #[cfg(windows)]
            Self::EjectDrive => "drive.eject",
            #[cfg(windows)]
            Self::FormatDrive => "drive.format",
            Self::ProtectFolder => "vault.protect",
            Self::UnlockFolder => "vault.unlock",
            Self::SetFolderIcon => "folder.set-icon",
            Self::ResetFolderIcon => "folder.reset-icon",
            Self::ExtractHere => "files.extract-here",
            Self::ExtractToFolder => "files.extract-to-folder",
            Self::ExtractTo => "files.extract-to",
            Self::Convert => "files.convert",
            Self::Compress => "files.compress",
            Self::Open => "selection.open",
            Self::Rename => "files.rename",
            Self::Copy => "files.copy",
            Self::Cut => "files.cut",
            Self::Paste => "files.paste",
            #[cfg(any(windows, target_os = "linux"))]
            Self::PasteShortcut => "files.paste-shortcut",
            Self::PasteSymlink => "files.paste-symlink",
            Self::Trash => "files.trash",
            Self::DeletePerm => "files.delete",
            Self::Refresh => "nav.refresh",
            Self::SelectAll => "edit.select-all",
            Self::Restore => "recycle.restore",
            Self::Properties => "files.properties",
            Self::NewFolder => "files.create-folder",
            Self::NewFile => "files.create-file",
            Self::OpenTerminal => "files.open-terminal",
        }
    }

    fn label_for(self, paths: &[PathBuf]) -> String {
        if self == Self::ExtractToFolder && paths.len() == 1 {
            let name = atlas_core::fs::archive::archive_stem(&paths[0]);
            return rust_i18n::t!("ctx_extract_to_named", name = name).to_string();
        }
        self.label()
    }
}

/// Explorer-style "View" submenu entries on the background menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewPreset {
    IconsXl,
    IconsLarge,
    IconsMedium,
    IconsSmall,
    List,
    Details,
    Tree,
    Columns,
}

const VIEW_PRESETS: &[ViewPreset] = &[
    ViewPreset::IconsXl,
    ViewPreset::IconsLarge,
    ViewPreset::IconsMedium,
    ViewPreset::IconsSmall,
    ViewPreset::List,
    ViewPreset::Details,
    ViewPreset::Tree,
    ViewPreset::Columns,
];

impl ViewPreset {
    fn label(self) -> String {
        match self {
            Self::IconsXl => rust_i18n::t!("view_icons_xl").to_string(),
            Self::IconsLarge => rust_i18n::t!("view_icons_large").to_string(),
            Self::IconsMedium => rust_i18n::t!("view_icons_medium").to_string(),
            Self::IconsSmall => rust_i18n::t!("view_icons_small").to_string(),
            Self::List => rust_i18n::t!("view_list").to_string(),
            Self::Details => rust_i18n::t!("view_details").to_string(),
            Self::Tree => rust_i18n::t!("view_tree").to_string(),
            Self::Columns => rust_i18n::t!("view_columns").to_string(),
        }
    }
    /// Grid thumbnail size; these land on the toolbar slider's 16px steps.
    fn thumbnail_size(self) -> Option<f32> {
        match self {
            Self::IconsXl => Some(256.0),
            Self::IconsLarge => Some(160.0),
            Self::IconsMedium => Some(96.0),
            Self::IconsSmall => Some(64.0),
            _ => None,
        }
    }
    fn view_mode(self) -> ViewMode {
        match self {
            Self::List => ViewMode::List,
            Self::Details => ViewMode::Details,
            Self::Tree => ViewMode::Tree,
            Self::Columns => ViewMode::Miller,
            _ => ViewMode::Grid,
        }
    }
    /// The preset that best describes a pane's current view.
    fn current(mode: &ViewMode, thumbnail_size: f32) -> Self {
        match mode {
            ViewMode::List => Self::List,
            ViewMode::Details => Self::Details,
            ViewMode::Tree => Self::Tree,
            ViewMode::Miller => Self::Columns,
            ViewMode::Grid => VIEW_PRESETS
                .iter()
                .copied()
                .filter_map(|preset| {
                    preset
                        .thumbnail_size()
                        .map(|size| (preset, (size - thumbnail_size).abs()))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(Self::IconsMedium, |(preset, _)| preset),
        }
    }
}

/// One entry of the "Sort by" group: a column, or a direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortChoice {
    Column(SortColumn),
    Dir(SortDir),
}

const SORT_CHOICES: [SortChoice; 6] = [
    SortChoice::Column(SortColumn::Name),
    SortChoice::Column(SortColumn::Modified),
    SortChoice::Column(SortColumn::Size),
    SortChoice::Column(SortColumn::Extension),
    SortChoice::Dir(SortDir::Asc),
    SortChoice::Dir(SortDir::Desc),
];

impl SortChoice {
    fn label(self) -> String {
        match self {
            Self::Column(SortColumn::Name) => rust_i18n::t!("column_name"),
            Self::Column(SortColumn::Modified) => rust_i18n::t!("column_modified"),
            Self::Column(SortColumn::Size) => rust_i18n::t!("column_size"),
            Self::Column(SortColumn::Extension | SortColumn::Kind) => rust_i18n::t!("column_type"),
            Self::Dir(SortDir::Asc) => rust_i18n::t!("ctx_sort_ascending"),
            Self::Dir(SortDir::Desc) => rust_i18n::t!("ctx_sort_descending"),
        }
        .to_string()
    }

    fn is_active(self, (col, dir): &(SortColumn, SortDir)) -> bool {
        match self {
            Self::Column(choice) => choice == *col,
            Self::Dir(choice) => choice == *dir,
        }
    }
}

/// What a row does when it is chosen.
#[derive(Clone)]
enum CtxAct {
    Separator,
    /// Plain words: still loading, nothing found.
    Note,
    /// The first tags of the profile, to toggle without opening their submenu.
    TagDots(Vec<TagDot>),
    Submenu(u32),
    Atlas(AtlasCmd),
    Native(u32),
    Ext {
        ext_id: String,
        cmd_id: String,
    },
    DesktopApp {
        app: DesktopApp,
        set_default: bool,
    },
    View(ViewPreset),
    Sort(SortChoice),
    Tag(TagId),
    TagCreate,
    #[cfg(windows)]
    ShellNew(usize),
}

#[derive(Clone)]
struct TagDot {
    id: TagId,
    name: SharedString,
    color: [u8; 3],
}

/// What stands before a row's label.
#[derive(Clone)]
enum Glyph {
    None,
    Icon(AtlasIcon),
    Image(Arc<RenderImage>),
    Dot([u8; 3]),
    /// The choice in effect, in a list where only one can be.
    Check,
}

/// One row of a panel. Built when its panel opens or its content changes, never while drawing.
#[derive(Clone)]
struct CtxItem {
    act: CtxAct,
    glyph: Glyph,
    label: SharedString,
    shortcut: Option<SharedString>,
    /// Submenu a search result comes from.
    within: Option<SharedString>,
    enabled: bool,
}

impl CtxItem {
    fn new(act: CtxAct, glyph: Glyph, label: impl Into<SharedString>) -> Self {
        Self {
            act,
            glyph,
            label: label.into(),
            shortcut: None,
            within: None,
            enabled: true,
        }
    }

    fn separator() -> Self {
        Self::new(CtxAct::Separator, Glyph::None, "")
    }

    fn note(text: impl Into<SharedString>) -> Self {
        Self::new(CtxAct::Note, Glyph::None, text)
    }

    /// Row of one of our own submenus.
    fn submenu(id: u32) -> Self {
        let (glyph, label) = match id {
            OPEN_WITH_GROUP => (AtlasIcon::AppWindow, rust_i18n::t!("open_with")),
            VIEW_GROUP => (AtlasIcon::Grid, rust_i18n::t!("ctx_view")),
            SORT_GROUP => (AtlasIcon::SortAscending, rust_i18n::t!("ctx_sort_by")),
            #[cfg(windows)]
            NEW_GROUP => (AtlasIcon::Plus, rust_i18n::t!("ctx_new")),
            PASTE_AS_GROUP => (AtlasIcon::Clipboard, rust_i18n::t!("ctx_paste_as")),
            TAGS_GROUP => (AtlasIcon::Tag, rust_i18n::t!("sidebar_tags")),
            QUICK_GROUP => (AtlasIcon::Lightning, rust_i18n::t!("ctx_quick_actions")),
            DEFAULT_APP_GROUP => (AtlasIcon::AppWindow, rust_i18n::t!("ctx_always_open_with")),
            _ => (AtlasIcon::DotsThree, rust_i18n::t!("ctx_more_options")),
        };
        Self::new(CtxAct::Submenu(id), Glyph::Icon(glyph), label.into_owned())
    }

    /// The same row, greyed out unless `on`.
    fn enabled_if(self, on: bool) -> Self {
        Self {
            enabled: on,
            ..self
        }
    }

    fn selectable(&self) -> bool {
        self.enabled
            && !matches!(
                self.act,
                CtxAct::Separator | CtxAct::Note | CtxAct::TagDots(_)
            )
    }
}

impl App {
    /// Determine whether `path` is a directory without running synchronous disk
    /// `stat()` on UNC/NAS paths or already-listed entries during UI rendering.
    /// `known_dir` carries directory knowledge gathered without a disk round-trip
    /// (sidebar bookmarks are folders by definition), so UNC targets such as
    /// `\\nas\share\Build.v2` keep directory actions.
    fn path_is_dir_nonblocking(&self, path: &std::path::Path, known_dir: Option<bool>) -> bool {
        if let Some(ts) = self.state.tab_states.get(&self.state.focused_tile) {
            if let Some(entry) = ts.entries.iter().find(|e| e.is_at(path)) {
                return entry.kind() == atlas_model::file_entry::FileKind::Dir;
            }
            for children in ts.tree.children.values() {
                if let Some(entry) = children.iter().find(|e| e.is_at(path)) {
                    return entry.kind() == atlas_model::file_entry::FileKind::Dir;
                }
            }
            for col in &ts.miller.columns {
                if let Some(entry) = col.entries.iter().find(|e| e.is_at(path)) {
                    return entry.kind() == atlas_model::file_entry::FileKind::Dir;
                }
            }
        }
        if let Some(known) = known_dir {
            // Known from context (e.g. a sidebar bookmark, which is a folder by
            // definition) without a disk stat.
            return known;
        }
        if is_unc_network_path(path) {
            // UNC/NAS directory membership is resolved by the network provider and
            // the UI thread must not run a blocking stat here, so the file extension
            // must not stand in for real metadata (e.g. `\\nas\share\Build.v2` is a
            // folder). Sidebar bookmarks pass their known directory type through
            // `known_dir`; unknown UNC targets are resolved off the UI thread instead
            // of being guessed from the extension here.
            return unc_network_path_is_dir(path);
        }
        path.is_dir()
    }

    /// Context-menu directory classification: sidebar bookmarks are folders by
    /// definition, so bookmark targets (including UNC network shares such as
    /// `\\nas\share\Build.v2`) keep directory actions without a disk probe.
    fn ctx_path_is_dir(&self, path: &std::path::Path) -> bool {
        self.path_is_dir_nonblocking(path, self.known_bookmark_dir(path))
    }

    /// Known directory type for a path gathered outside a disk round-trip; `None`
    /// when the surrounding context does not establish it (e.g. regular files).
    fn known_bookmark_dir(&self, path: &std::path::Path) -> Option<bool> {
        self.state
            .profiles
            .active()
            .bookmarks
            .iter()
            .any(|b| b.path.as_path() == path)
            .then_some(true)
    }

    /// Open the right-click menu for `paths` anchored at `anchor` (window-logical px).
    pub(crate) fn open_ctx_menu(
        &mut self,
        paths: Vec<PathBuf>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_ctx_menu(paths, false, anchor, window, cx);
    }

    /// Open the background right-click menu anchored at `anchor` (no file selection).
    pub(crate) fn open_background_ctx_menu(
        &mut self,
        current_dir: Option<PathBuf>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_ctx_menu(current_dir.into_iter().collect(), true, anchor, window, cx);
    }

    fn show_ctx_menu(
        &mut self,
        paths: Vec<PathBuf>,
        background: bool,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() && !background {
            return;
        }
        self.close_type_filter_menu(cx);
        self.close_breadcrumb_menu(cx);
        if !background {
            self.request_ctx_tags(&paths);
        }
        self.ctx_menu_seq += 1;
        let menu_id = self.ctx_menu_seq;

        let private = paths.iter().any(|p| atlas_core::vault::is_private_path(p));
        // A cached list, if any, stands in until the shell answers.
        #[cfg(windows)]
        let (cache_key, cached) = if !private && self.ctx_shell_applies(&paths, background) {
            self.request_native_menu(menu_id, &paths, background)
        } else {
            (None, Some(Vec::new()))
        };
        #[cfg(not(windows))]
        let (cache_key, cached): (Option<String>, Option<Vec<UiNativeItem>>) =
            (None, Some(Vec::new()));
        let loading = cached.is_none();
        let native = cached.unwrap_or_default();
        let stale = !native.is_empty();

        let (ext_cmds, desktop_apps) = if background || private {
            (Vec::new(), Vec::new())
        } else {
            let selection: Vec<(Option<String>, bool)> = paths
                .iter()
                .map(|p| {
                    (
                        p.extension().map(|e| e.to_string_lossy().to_lowercase()),
                        false,
                    )
                })
                .collect();
            let apps = paths
                .first()
                .filter(|_| !self.ctx_in_recycle_bin(&paths))
                .map(|p| atlas_core::fs::desktop_apps::apps_for_file(p))
                .unwrap_or_default();
            (self.ext_registry.context_commands_for(&selection), apps)
        };
        // The shell offers "Open with" on files; on folders only some applications do.
        let open_with = !background
            && (!desktop_apps.is_empty()
                || native.iter().any(native_open_with)
                || (loading && !paths.iter().take(16).all(|p| self.ctx_path_is_dir(p))));

        let input = crate::ui::text_input::single_line(window, cx, "", "");
        window.focus(&input.read(cx).focus_handle(cx), cx);
        let input_sub = cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.ctx_query_changed(cx);
            }
        });
        self.ctx_menu = Some(CtxMenuState {
            menu_id,
            input,
            _input_sub: input_sub,
            anchor,
            screen_pt: cursor_screen_pos(),
            paths,
            more: loading || stale,
            native,
            loading,
            stale,
            cache_key,
            background,
            ext_cmds,
            desktop_apps,
            #[cfg(windows)]
            shell_new_templates: if background {
                atlas_win_space::shell_new::cached_templates()
            } else {
                Vec::new()
            },
            open_with,
            view: window.viewport_size(),
            levels: Vec::new(),
            active: 0,
            pointer: render::CtxPointer::resting_at(window.mouse_position()),
        });
        let items = self.ctx_root_items();
        if let Some(menu) = self.ctx_menu.as_mut() {
            menu.levels.push(render::CtxLevel::new(None, items));
        }
        // Cached pane content must drop its tooltip builder even if the pointer
        // has not moved (including a menu opened from the keyboard).
        self.notify_all_panes(cx);
        cx.notify();
    }

    /// Load the tags of paths never asked about, so the dots and checks are right at once.
    fn request_ctx_tags(&mut self, paths: &[PathBuf]) {
        let unknown: Vec<PathBuf> = paths
            .iter()
            .filter(|p| !self.state.tag_cache.knows(p))
            .cloned()
            .collect();
        if unknown.is_empty() {
            return;
        }
        for path in &unknown {
            self.state
                .tag_cache
                .for_path
                .entry(path.clone())
                .or_default();
        }
        let _ = self
            .tag_db_tx
            .send(atlas_core::fs::tag_db::TagDbCmd::QueryTagsForPaths(unknown));
    }

    /// Whether the pane shows these files, unlike a folder of the sidebar.
    fn ctx_in_pane(&self, paths: &[PathBuf]) -> bool {
        paths
            .first()
            .is_some_and(|path| self.selected_paths().contains(path))
    }

    /// What lists the selected files: in column view, the column that has the keyboard.
    pub(crate) fn focused_location(&self) -> Option<&Location> {
        let tab = self.state.active_tab_data()?;
        let column = self
            .state
            .active_tab_state()
            .filter(|_| tab.view_mode == ViewMode::Miller)
            .and_then(|state| state.miller.columns.get(state.miller.focused));
        Some(column.map_or(&tab.location, |column| &column.location))
    }

    fn ctx_in_recycle_bin(&self, paths: &[PathBuf]) -> bool {
        self.focused_location() == Some(&Location::RecycleBin) && self.ctx_in_pane(paths)
    }

    fn ctx_in_archive(&self, paths: &[PathBuf]) -> bool {
        self.focused_location().is_some_and(Location::is_archive) && self.ctx_in_pane(paths)
    }

    /// Whether the shell has a menu for this. It needs one parent folder, except a single
    /// drive root, which it binds through "This PC"; and `$R` paths of the recycle bin are
    /// not shell objects.
    #[cfg(windows)]
    fn ctx_shell_applies(&self, paths: &[PathBuf], background: bool) -> bool {
        let Some(first) = paths.first() else {
            return false;
        };
        let same_parent = first
            .parent()
            .is_some_and(|parent| paths.iter().all(|p| p.parent() == Some(parent)));
        background
            || (!self.ctx_in_recycle_bin(paths)
                && (same_parent || (paths.len() == 1 && atlas_core::cleanup::is_drive_root(first))))
    }

    /// Ask the shell for its items. Returns the cache key and the last known list, if any.
    #[cfg(windows)]
    fn request_native_menu(
        &self,
        id: u64,
        paths: &[PathBuf],
        background: bool,
    ) -> (Option<String>, Option<Vec<UiNativeItem>>) {
        use crate::shell_menu::ShellMenuRequest;
        let Some(handle) = &self.shell_menu else {
            return (None, Some(Vec::new()));
        };
        handle.send(match paths {
            [dir, ..] if background => ShellMenuRequest::BuildBackground {
                id,
                dir: dir.clone(),
            },
            _ => ShellMenuRequest::Build {
                id,
                paths: paths.to_vec(),
            },
        });
        let key = native_cache_key(paths, background, |p| self.ctx_path_is_dir(p));
        let cached = key
            .as_ref()
            .and_then(|key| self.ctx_native.items.get(key))
            .cloned();
        (key, cached)
    }

    /// Close the menu, dismissing the worker's COM objects (Windows).
    pub(crate) fn close_ctx_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.ctx_menu.take() {
            #[cfg(windows)]
            if let Some(handle) = &self.shell_menu {
                handle.send(crate::shell_menu::ShellMenuRequest::Dismiss { id: menu.menu_id });
            }
            #[cfg(not(windows))]
            drop(menu);
        }
        cx.notify();
    }

    /// Drain shell-worker events into the open menu. Returns whether anything
    /// changed (so the event-driven drain repaints). Windows-only.
    #[cfg(windows)]
    pub(crate) fn drain_shell_menu_events(&mut self, cx: &mut Context<Self>) -> bool {
        use crate::shell_menu::{ShellMenuEvent, ShellMenuRequest};
        let Some(handle) = self.shell_menu.clone() else {
            return false;
        };
        let events = handle.drain_events();
        if events.is_empty() {
            return false;
        }
        let mut dirty = false;
        for ev in events {
            match ev {
                ShellMenuEvent::Built { id, mut items } => {
                    // A leaf clicked on the cached guess: run it now by title.
                    if self.ctx_native.pending.as_ref().is_some_and(|p| p.0 == id) {
                        if let Some((_, title, screen_pt)) = self.ctx_native.pending.take() {
                            let hit = items.iter().find(|i| {
                                matches!(i.kind, crate::shell_menu::NativeItemKind::Normal)
                                    && !i.disabled
                                    && i.title == title
                            });
                            handle.send(match hit {
                                Some(item) => ShellMenuRequest::Invoke {
                                    id,
                                    item_id: item.id,
                                    screen_pt,
                                },
                                None => ShellMenuRequest::Dismiss { id },
                            });
                        }
                        continue;
                    }
                    let Some(menu) = self.ctx_menu.as_ref().filter(|m| m.menu_id == id) else {
                        handle.send(ShellMenuRequest::Dismiss { id });
                        continue;
                    };
                    if !menu.background {
                        // Only the selection menu provides Atlas Properties.
                        // Keep the native action in background menus and submenus.
                        items.retain(|item| !native_properties_item(item));
                    }
                    let key = menu.cache_key.clone();
                    let ui = native_items_to_ui(items);
                    if let (Some(key), false) = (key, ui.is_empty()) {
                        if self.ctx_native.items.len() >= NATIVE_CACHE_MAX {
                            self.ctx_native.items.clear();
                        }
                        self.ctx_native.items.insert(key, ui.clone());
                    }
                    self.ctx_native_arrived(ui, cx);
                    dirty = true;
                }
                ShellMenuEvent::Prewarmed { key, items } => {
                    let selection: Vec<_> = items
                        .iter()
                        .filter(|item| !native_properties_item(item))
                        .cloned()
                        .collect();
                    self.ctx_native
                        .items
                        .entry(format!("sel|{key}"))
                        .or_insert_with(|| native_items_to_ui(selection));
                }
                ShellMenuEvent::SubmenuExpanded { id, item_id, items } => {
                    let Some(menu) = self.ctx_menu.as_mut().filter(|m| m.menu_id == id) else {
                        continue;
                    };
                    let mut slot = Some(native_items_to_ui(items));
                    fill_submenu(&mut menu.native, item_id, &mut slot);
                    self.ctx_rebuild(cx);
                    dirty = true;
                }
                ShellMenuEvent::InvokeDone { id, result } => {
                    if let Err(e) = result {
                        tracing::warn!(menu_id = id, "shell invoke failed: {e}");
                    }
                    // Stateful shell extensions (e.g. Link Shell Extension "Pick Link
                    // Source" → "Drop As..." / "Cancel Link Source Creation") change
                    // the items shown on the very next right-click; drop cached menus.
                    self.ctx_native.items.clear();
                    handle.send(ShellMenuRequest::Dismiss { id });
                    if self.ctx_menu.as_ref().map(|m| m.menu_id) == Some(id) {
                        self.ctx_menu = None;
                    }
                    dirty = true;
                }
            }
        }
        if dirty {
            cx.notify();
        }
        dirty
    }

    /// The shell's own items are here. Ids of a cached list are only good for drawing, so
    /// submenus already open are carried over by title.
    #[cfg(any(windows, feature = "ui-lab"))]
    fn ctx_native_arrived(&mut self, items: Vec<UiNativeItem>, cx: &mut Context<Self>) {
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        let known = std::mem::replace(&mut menu.native, items);
        menu.loading = false;
        menu.stale = false;
        for ix in 1..menu.levels.len() {
            let Some(before) = menu.levels[ix]
                .group
                .and_then(|id| find_native(&known, &|item| item.id == id))
            else {
                continue;
            };
            let now = find_native(&menu.native, &|item| {
                item.title == before.title && matches!(item.kind, UiItemKind::Submenu { .. })
            });
            let Some(now) = now else {
                menu.levels.truncate(ix);
                break;
            };
            menu.levels[ix].group = Some(now.id);
        }
        #[cfg(windows)]
        self.ctx_request_children(1);
        self.ctx_rebuild(cx);
    }

    /// Ask the shell for the submenus open from level `first` on that are still empty.
    #[cfg(windows)]
    fn ctx_request_children(&self, first: usize) {
        let (Some(menu), Some(handle)) = (&self.ctx_menu, &self.shell_menu) else {
            return;
        };
        if menu.stale {
            return;
        }
        for group in menu.levels.iter().skip(first).filter_map(|l| l.group) {
            let mut empty: Vec<&UiNativeItem> = Vec::new();
            if group == OPEN_WITH_GROUP {
                empty.extend(menu.native.iter().filter(|item| native_open_with(item)));
            } else {
                empty.extend(find_native(&menu.native, &|item| item.id == group));
            }
            for item in empty {
                if matches!(item.kind, UiItemKind::Submenu { children: None }) {
                    handle.send(crate::shell_menu::ShellMenuRequest::ExpandSubmenu {
                        id: menu.menu_id,
                        item_id: item.id,
                    });
                }
            }
        }
    }

    /// The focus handle of the context menu's search input, for `sync_overlay_focus`.
    pub(crate) fn ctx_menu_focus(&self, cx: &Context<Self>) -> Option<FocusHandle> {
        self.ctx_menu
            .as_ref()
            .map(|menu| menu.input.read(cx).focus_handle(cx))
    }

    fn ctx_command(&self, cmd: AtlasCmd) -> CtxItem {
        let paths = self
            .ctx_menu
            .as_ref()
            .map_or(&[][..], |menu| menu.paths.as_slice());
        CtxItem {
            shortcut: self
                .command_shortcut_keystroke(cmd.command_id())
                .map(|keys| Kbd::format(&keys).into()),
            ..CtxItem::new(
                CtxAct::Atlas(cmd),
                Glyph::Icon(cmd.glyph()),
                cmd.label_for(paths),
            )
        }
    }

    /// The row of a submenu, or its only command in its place.
    fn ctx_group(&self, id: u32) -> Option<CtxItem> {
        let mut items = self.ctx_group_items(id);
        if items.len() > 1 {
            Some(CtxItem::submenu(id))
        } else {
            items.pop()
        }
    }

    /// The row of a submenu the shell fills: greyed out rather than removed when it stays empty.
    fn ctx_shell_group(&self, id: u32) -> CtxItem {
        let loading = self.ctx_menu.as_ref().is_some_and(|menu| menu.loading);
        let filled = loading || self.ctx_group_items(id).iter().any(CtxItem::selectable);
        CtxItem::submenu(id).enabled_if(filled)
    }

    /// Rows of the menu itself, in Finder's order.
    fn ctx_root_items(&self) -> Vec<CtxItem> {
        let Some(menu) = self.ctx_menu.as_ref() else {
            return Vec::new();
        };
        let cmd = |cmd| self.ctx_command(cmd);
        let line = CtxItem::separator;
        let mut rows = Vec::new();
        let volume = !menu.background
            && menu.paths.len() == 1
            && atlas_core::cleanup::is_drive_root(&menu.paths[0]);
        if menu.background {
            // The keyboard also opens this menu away from any folder: an archive, a tag and the
            // recycle bin take nothing in, a cloud folder only files.
            let folder = !menu.paths.is_empty();
            let place = self.effective_pane_location(self.state.focused_tile);
            let room = folder
                || place.is_some_and(|at| {
                    use Location::{Archive, RecycleBin, Tag};
                    !matches!(at, Archive { .. } | Tag(_) | RecycleBin)
                });
            rows.push(cmd(AtlasCmd::NewFolder).enabled_if(room));
            #[cfg(windows)]
            rows.extend(self.ctx_group(NEW_GROUP).map(|row| row.enabled_if(room)));
            #[cfg(not(windows))]
            rows.push(cmd(AtlasCmd::NewFile).enabled_if(room));
            rows.extend([line(), cmd(AtlasCmd::Paste).enabled_if(room)]);
            let paste_as = self.ctx_group(PASTE_AS_GROUP);
            rows.extend(paste_as.map(|row| row.enabled_if(folder)));
            rows.extend([
                cmd(AtlasCmd::SelectAll),
                line(),
                CtxItem::submenu(VIEW_GROUP),
                CtxItem::submenu(SORT_GROUP),
                line(),
                cmd(AtlasCmd::OpenTerminal).enabled_if(folder),
                cmd(AtlasCmd::Refresh),
            ]);
        } else if self.ctx_in_recycle_bin(&menu.paths) {
            rows.extend([
                cmd(AtlasCmd::Restore),
                cmd(AtlasCmd::Cut),
                line(),
                cmd(AtlasCmd::Properties),
                line(),
                cmd(AtlasCmd::DeletePerm),
            ]);
        } else if menu
            .paths
            .iter()
            .any(|p| atlas_core::vault::is_private_path(p))
        {
            rows.push(cmd(AtlasCmd::UnlockFolder));
        } else if cfg!(windows) && volume {
            // A Windows drive gets a drive menu; a Linux mount point is also an
            // ordinary folder, so it keeps the folder actions and gains Disk cleanup.
            rows.extend([cmd(AtlasCmd::Open), line(), cmd(AtlasCmd::Paste)]);
            rows.extend(self.ctx_group(PASTE_AS_GROUP));
            rows.extend([line(), cmd(AtlasCmd::DiskCleanup)]);
            #[cfg(windows)]
            {
                let caps = atlas_win_space::drive_ops::drive_capabilities(&menu.paths[0]);
                if caps.can_eject {
                    rows.push(cmd(AtlasCmd::EjectDrive));
                }
                if caps.can_format {
                    rows.push(cmd(AtlasCmd::FormatDrive));
                }
            }
            rows.extend([line(), cmd(AtlasCmd::Properties)]);
        } else {
            self.push_ctx_file_rows(menu, volume, &mut rows);
        }
        if menu.more {
            rows.extend([line(), self.ctx_shell_group(MORE_GROUP)]);
        }
        sanitize_separators(rows)
    }

    /// Files and folders: open, change, copy, tag, inspect, throw away.
    fn push_ctx_file_rows(&self, menu: &CtxMenuState, volume: bool, rows: &mut Vec<CtxItem>) {
        let line = CtxItem::separator;
        let cmd = |cmd| self.ctx_command(cmd);
        let in_archive = self.ctx_in_archive(&menu.paths);
        // What only works on real files stays in place, greyed out, inside an archive.
        let on_disk = |cmd| self.ctx_command(cmd).enabled_if(!in_archive);

        rows.push(cmd(AtlasCmd::Open));
        if menu.open_with {
            rows.push(self.ctx_shell_group(OPEN_WITH_GROUP));
        }
        rows.push(line());
        if !in_archive
            && menu
                .paths
                .iter()
                .all(|p| atlas_core::fs::archive::is_archive_path(p) && !self.ctx_path_is_dir(p))
        {
            rows.extend([
                cmd(AtlasCmd::ExtractHere),
                cmd(AtlasCmd::ExtractToFolder),
                cmd(AtlasCmd::ExtractTo),
                line(),
            ]);
        }
        // A place of the sidebar stays where it is: the list is where files are renamed,
        // moved and thrown away.
        let listed = self.ctx_in_pane(&menu.paths);
        if listed {
            rows.push(on_disk(AtlasCmd::Rename));
        }
        if !in_archive {
            rows.push(cmd(AtlasCmd::Compress));
        }
        rows.extend(self.ctx_group(QUICK_GROUP));
        rows.extend([line(), on_disk(AtlasCmd::Copy)]);
        if listed {
            rows.push(on_disk(AtlasCmd::Cut));
        }
        if self.ctx_single_dir(menu) {
            rows.push(on_disk(AtlasCmd::Paste));
            let paste_as = self.ctx_group(PASTE_AS_GROUP);
            rows.extend(paste_as.map(|row| row.enabled_if(!in_archive)));
        }
        rows.push(line());
        if !in_archive {
            let dots: Vec<TagDot> = self
                .state
                .tag_cache
                .visible_defs(&self.state.profiles.active().name)
                .take(DOTS)
                .map(|def| TagDot {
                    id: def.id,
                    name: def.name.clone().into(),
                    color: def.color,
                })
                .collect();
            if !dots.is_empty() {
                rows.push(CtxItem::new(CtxAct::TagDots(dots), Glyph::None, ""));
            }
            rows.extend(self.ctx_group(TAGS_GROUP));
        }
        rows.extend([line(), cmd(AtlasCmd::Properties)]);
        if volume {
            rows.push(cmd(AtlasCmd::DiskCleanup));
        }
        if listed {
            rows.extend([
                line(),
                on_disk(AtlasCmd::Trash),
                on_disk(AtlasCmd::DeletePerm),
            ]);
        }
    }

    fn ctx_single_dir(&self, menu: &CtxMenuState) -> bool {
        matches!(menu.paths.as_slice(), [path] if self.ctx_path_is_dir(path))
    }

    /// Rows of a submenu: one of ours, or the shell item called `id`.
    fn ctx_group_items(&self, id: u32) -> Vec<CtxItem> {
        let Some(menu) = self.ctx_menu.as_ref() else {
            return Vec::new();
        };
        let loading = || CtxItem::note(rust_i18n::t!("root_loading").into_owned());
        let mut rows = Vec::new();
        match id {
            #[cfg(windows)]
            NEW_GROUP => {
                rows.extend([self.ctx_command(AtlasCmd::NewFile), CtxItem::separator()]);
                rows.extend(menu.shell_new_templates.iter().enumerate().map(
                    |(index, template)| {
                        CtxItem::new(
                            CtxAct::ShellNew(index),
                            Glyph::Icon(AtlasIcon::File),
                            template.label.clone(),
                        )
                    },
                ));
            }
            PASTE_AS_GROUP => {
                #[cfg(any(windows, target_os = "linux"))]
                rows.push(self.ctx_command(AtlasCmd::PasteShortcut));
                rows.push(self.ctx_command(AtlasCmd::PasteSymlink));
            }
            VIEW_GROUP => {
                let current = self
                    .state
                    .active_tab_data()
                    .map_or(ViewPreset::Details, |tab| {
                        ViewPreset::current(&tab.view_mode, tab.thumbnail_size)
                    });
                rows.extend(VIEW_PRESETS.iter().map(|preset| {
                    CtxItem::new(
                        CtxAct::View(*preset),
                        checked(*preset == current),
                        preset.label(),
                    )
                }));
            }
            SORT_GROUP => {
                let sort = self.focused_sort();
                for choice in SORT_CHOICES {
                    if choice == SortChoice::Dir(SortDir::Asc) {
                        rows.push(CtxItem::separator());
                    }
                    rows.push(CtxItem::new(
                        CtxAct::Sort(choice),
                        checked(choice.is_active(&sort)),
                        choice.label(),
                    ));
                }
            }
            TAGS_GROUP => {
                let tags = &self.state.tag_cache;
                rows.extend(
                    tags.visible_defs(&self.state.profiles.active().name)
                        .map(|def| {
                            CtxItem::new(
                                CtxAct::Tag(def.id),
                                Glyph::Dot(def.color),
                                def.name.clone(),
                            )
                        }),
                );
                rows.push(CtxItem::separator());
                rows.push(CtxItem::new(
                    CtxAct::TagCreate,
                    Glyph::Icon(AtlasIcon::Plus),
                    rust_i18n::t!("ctx_new_tag").into_owned(),
                ));
            }
            QUICK_GROUP => {
                if !self.ctx_in_archive(&menu.paths) {
                    rows.push(self.ctx_command(AtlasCmd::Convert));
                    if let ([path], true) = (menu.paths.as_slice(), self.ctx_single_dir(menu)) {
                        rows.push(self.ctx_command(AtlasCmd::ProtectFolder));
                        rows.push(self.ctx_command(AtlasCmd::SetFolderIcon));
                        if self.state.settings.custom_folder_icon(path).is_some() {
                            rows.push(self.ctx_command(AtlasCmd::ResetFolderIcon));
                        }
                    }
                }
                rows.extend(menu.ext_cmds.iter().map(|cmd| {
                    CtxItem::new(
                        CtxAct::Ext {
                            ext_id: cmd.ext_id.clone(),
                            cmd_id: cmd.command.id.clone(),
                        },
                        Glyph::Icon(AtlasIcon::PuzzlePiece),
                        cmd.command.title.clone(),
                    )
                }));
            }
            OPEN_WITH_GROUP | DEFAULT_APP_GROUP => {
                rows.extend(menu.desktop_apps.iter().map(|app| {
                    CtxItem::new(
                        CtxAct::DesktopApp {
                            app: app.clone(),
                            set_default: id == DEFAULT_APP_GROUP,
                        },
                        Glyph::None,
                        app.name.clone(),
                    )
                }));
                if id == OPEN_WITH_GROUP {
                    rows.push(CtxItem::separator());
                    let mut own = Vec::new();
                    for item in menu.native.iter().filter(|item| native_open_with(item)) {
                        match &item.kind {
                            UiItemKind::Submenu {
                                children: Some(children),
                            } => rows.extend(native_rows(children)),
                            UiItemKind::Submenu { children: None } => rows.push(loading()),
                            _ => own.extend(native_rows(std::slice::from_ref(item))),
                        }
                    }
                    // Applications with a command of their own join the others: choosing
                    // another one comes last.
                    let last = rows
                        .iter()
                        .rposition(|row| matches!(row.act, CtxAct::Separator))
                        .unwrap_or(rows.len());
                    rows.splice(last..last, own);
                    if menu.loading {
                        rows.push(loading());
                    }
                    if !menu.desktop_apps.is_empty() {
                        rows.push(CtxItem::separator());
                        // No glyph: applications have none here, and one alone would indent them.
                        rows.push(CtxItem {
                            glyph: Glyph::None,
                            ..CtxItem::submenu(DEFAULT_APP_GROUP)
                        });
                    }
                }
            }
            MORE_GROUP => {
                let shown: Vec<UiNativeItem> = menu
                    .native
                    .iter()
                    .filter(|item| !(menu.open_with && native_open_with(item)))
                    .cloned()
                    .collect();
                #[cfg(windows)]
                let shown: Vec<UiNativeItem> = shown
                    .into_iter()
                    .filter(|item| !(menu.background && native_new_submenu(item)))
                    .collect();
                rows.extend(native_rows(&shown));
                if menu.loading {
                    rows.push(loading());
                }
            }
            _ => match find_native(&menu.native, &|item| item.id == id).map(|item| &item.kind) {
                Some(UiItemKind::Submenu {
                    children: Some(children),
                }) => rows.extend(native_rows(children)),
                Some(UiItemKind::Submenu { children: None }) => rows.push(loading()),
                _ => {}
            },
        }
        sanitize_separators(rows)
    }

    /// Every command of the menu and its submenus that answers to `query`, best first.
    fn ctx_search_items(&self, query: &str) -> Vec<CtxItem> {
        let mut found = Vec::new();
        self.collect_ctx_commands(self.ctx_root_items(), None, &mut found);
        let titles: Vec<String> = found
            .iter()
            .map(|item| match &item.within {
                Some(within) => format!("{within} {}", item.label),
                None => item.label.to_string(),
            })
            .collect();
        let hits: Vec<CtxItem> = rank_titles(query, &titles)
            .into_iter()
            .map(|ix| found[ix].clone())
            .collect();
        if hits.is_empty() {
            return vec![CtxItem::note(
                rust_i18n::t!("palette_no_results").into_owned(),
            )];
        }
        hits
    }

    fn collect_ctx_commands(
        &self,
        items: Vec<CtxItem>,
        within: Option<&SharedString>,
        found: &mut Vec<CtxItem>,
    ) {
        for item in items.into_iter().filter(CtxItem::selectable) {
            if let CtxAct::Submenu(id) = item.act {
                self.collect_ctx_commands(self.ctx_group_items(id), Some(&item.label), found);
            } else {
                found.push(CtxItem {
                    within: within.cloned(),
                    ..item
                });
            }
        }
    }

    /// Run a row. A submenu opens with its first row highlighted when `from_keyboard`.
    fn ctx_activate(
        &mut self,
        level: usize,
        row: usize,
        from_keyboard: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self
            .ctx_menu
            .as_ref()
            .and_then(|menu| menu.levels.get(level)?.items.get(row))
            .filter(|item| item.selectable())
        else {
            return;
        };
        match item.act.clone() {
            CtxAct::Separator | CtxAct::Note | CtxAct::TagDots(_) => {}
            CtxAct::Submenu(_) => self.ctx_open_level(level, row, from_keyboard, cx),
            CtxAct::Atlas(cmd) => self.run_ctx_atlas(cmd, cx),
            CtxAct::Native(id) => self.run_ctx_native(id, cx),
            CtxAct::Ext { ext_id, cmd_id } => self.run_ctx_ext(&ext_id, &cmd_id, cx),
            CtxAct::DesktopApp { app, set_default } => {
                self.run_ctx_desktop_app(&app, set_default, cx);
            }
            CtxAct::View(preset) => self.run_ctx_view(preset, cx),
            CtxAct::Sort(choice) => self.run_ctx_sort(choice, cx),
            CtxAct::Tag(id) => self.toggle_ctx_tag(id, cx),
            CtxAct::TagCreate => self.open_ctx_create_tag(cx),
            #[cfg(windows)]
            CtxAct::ShellNew(index) => self.run_ctx_shell_new(index, cx),
        }
    }

    #[cfg(windows)]
    fn run_ctx_shell_new(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(template) = self
            .ctx_menu
            .as_ref()
            .and_then(|m| m.shell_new_templates.get(index))
            .cloned()
        else {
            return;
        };
        let target_dir = self
            .ctx_menu
            .as_ref()
            .and_then(|m| m.paths.first().cloned())
            .or_else(|| {
                self.state
                    .active_tab_data()
                    .and_then(|t| t.location.fs_dir().map(PathBuf::from))
            });
        self.close_ctx_menu(cx);
        let Some(dir) = target_dir else {
            return;
        };
        let tile = self.state.focused_tile;
        // Creating a template can block on slow (e.g. SMB) destinations, so it
        // runs on a worker thread; selection/rename are applied on the UI
        // thread when the completion event drains, and only if the captured
        // pane still shows the destination directory.
        let Some(queue) = self.dnd.as_ref().map(|dnd| dnd.action_queue.clone()) else {
            match atlas_win_space::shell_new::create_from_template(&dir, &template) {
                Ok(created) => {
                    self.pending_select = Some((tile, created.clone()));
                    self.pending_rename = Some((tile, created.clone(), true));
                    let affected = self.affected_tabs_for_path(&created);
                    self.refresh_tabs(affected);
                    cx.notify();
                }
                Err(err) => {
                    self.toast_error(create_failed(&template.label, &err));
                    cx.notify();
                }
            }
            return;
        };
        let label = template.label.clone();
        std::thread::spawn(move || {
            let event = match atlas_win_space::shell_new::create_from_template(&dir, &template) {
                Ok(path) => crate::dnd::windows::DndEvent::ShellNewCreated { tile, dir, path },
                Err(err) => crate::dnd::windows::DndEvent::Error(create_failed(&label, &err)),
            };
            if let Some(mut events) = queue.lock().or_else(atlas_model::sync::recover).ok() {
                events.push(event);
            }
            crate::ui_wake::wake();
        });
    }

    fn run_ctx_view(&mut self, preset: ViewPreset, cx: &mut Context<Self>) {
        self.close_ctx_menu(cx);
        let pane = self.state.focused_tile;
        match preset.thumbnail_size() {
            Some(size) => self.set_pane_grid_thumbnail_size(pane, size),
            None => self.set_pane_view_mode(pane, preset.view_mode()),
        };
        cx.notify();
    }

    fn run_ctx_sort(&mut self, choice: SortChoice, cx: &mut Context<Self>) {
        self.close_ctx_menu(cx);
        let (col, dir) = self.focused_sort();
        let (col, dir) = match choice {
            SortChoice::Column(col) => (col, dir),
            SortChoice::Dir(dir) => (col, dir),
        };
        self.process_actions([Action::SetSort { col, dir }]);
        cx.notify();
    }

    /// Sort column and direction of the focused pane.
    fn focused_sort(&self) -> (SortColumn, SortDir) {
        self.tab_data_for(self.state.focused_tile)
            .map(|tab| (tab.sort_col.clone(), tab.sort_dir.clone()))
            .unwrap_or_default()
    }

    /// Whether every file the menu is about wears this tag.
    fn ctx_tag_assigned(&self, id: TagId) -> bool {
        self.ctx_menu.as_ref().is_some_and(|menu| {
            crate::ui::tag_picker_menu::all_wear(&self.state.tag_cache, id, &menu.paths)
        })
    }

    /// The menu stays open, so several tags can be set in one visit.
    fn toggle_ctx_tag(&mut self, id: TagId, cx: &mut Context<Self>) {
        if let Some(paths) = self.ctx_menu.as_ref().map(|menu| menu.paths.clone()) {
            self.toggle_tag(id, paths, cx);
        }
    }

    fn open_ctx_create_tag(&mut self, cx: &mut Context<Self>) {
        let paths = self
            .ctx_menu
            .as_ref()
            .map(|state| state.paths.clone())
            .unwrap_or_default();
        self.close_ctx_menu(cx);
        self.process_actions(vec![Action::OpenCreateTagOverlay { global: false }]);
        self.state.profile_ui.new_tag_paths = paths;
        cx.notify();
    }

    pub(crate) fn run_ctx_desktop_app(
        &mut self,
        app: &atlas_core::fs::desktop_apps::DesktopApp,
        set_default: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.ctx_menu.take() {
            if set_default {
                if let Some(first) = state.paths.first() {
                    match atlas_core::fs::desktop_apps::set_default_app_for_file(app, first) {
                        Ok(()) => {
                            self.toast_info(
                                rust_i18n::t!("toast_default_app_set", app = app.name).into_owned(),
                            );
                        }
                        Err(err) => {
                            self.toast_error(
                                rust_i18n::t!("toast_default_app_error", error = err).into_owned(),
                            );
                        }
                    }
                }
            }
            let _ = atlas_core::fs::desktop_apps::launch_desktop_app(app, &state.paths);
        }

        cx.notify();
    }

    fn run_ctx_ext(&mut self, ext_id: &str, cmd_id: &str, cx: &mut Context<Self>) {
        self.close_ctx_menu(cx);
        self.handle_ext_action(crate::app::ext::ExtAction::Run {
            ext_id: ext_id.to_string(),
            cmd_id: cmd_id.to_string(),
        });
        cx.notify();
    }

    #[cfg(feature = "ui-lab")]
    pub(crate) fn diagnostic_cleanup_menu(
        &mut self,
        path: PathBuf,
        activate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.open_ctx_menu(
            vec![path],
            gpui::point(gpui::px(400.), gpui::px(180.)),
            window,
            cx,
        );
        let available = self
            .ctx_root_items()
            .iter()
            .any(|item| matches!(item.act, CtxAct::Atlas(AtlasCmd::DiskCleanup)));
        if available && activate {
            let paths = self.ctx_menu.as_ref().map(|m| m.paths.clone());
            self.run_ctx_atlas(AtlasCmd::DiskCleanup, cx);
            assert!(
                self.cleanup_panel.is_some(),
                "Cleanup menu command did not open the panel: {paths:?}"
            );
        } else {
            self.close_ctx_menu(cx);
        }
        available
    }

    /// Run an Atlas command against the current selection, then close. We call the
    /// App methods directly (rather than dispatching the gpui action) so the menu's
    /// focused search input can't intercept `Copy`/`Cut`/`Paste` as text edits.
    fn run_ctx_atlas(&mut self, cmd: AtlasCmd, cx: &mut Context<Self>) {
        let menu_paths = self
            .ctx_menu
            .as_ref()
            .filter(|m| !m.background)
            .map(|m| m.paths.clone())
            .unwrap_or_default();
        // The folder it was opened on, for what goes into one.
        let folder = self
            .ctx_menu
            .as_ref()
            .filter(|menu| menu.background || self.ctx_single_dir(menu))
            .and_then(|menu| menu.paths.first().cloned());
        // Copying and deleting take their files from the pane when it shows a cloud drive or
        // the recycle bin: a folder of the sidebar has to go round that.
        let aside = !menu_paths.is_empty() && !self.ctx_in_pane(&menu_paths);
        self.close_ctx_menu(cx);
        match cmd {
            AtlasCmd::DiskCleanup => {
                if let [path] = menu_paths.as_slice() {
                    self.open_disk_cleanup(path.clone(), cx);
                }
            }
            #[cfg(windows)]
            AtlasCmd::EjectDrive => {
                use atlas_win_space::drive_ops::EjectError;
                if let [path] = menu_paths.as_slice() {
                    let drive_path = path.clone();
                    let drive_label = crate::ui::humanize::folder_name(path);
                    // Navigate any tabs currently inside this drive away so Atlas
                    // closes its ReadDirectoryChangesW handles before locking/dismounting.
                    let fallback_dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from(r"C:\"));
                    let tabs_on_drive: Vec<_> = self
                        .state
                        .all_pane_tile_ids()
                        .into_iter()
                        .filter(|&tile| {
                            self.tab_data_for(tile)
                                .and_then(|t| t.location.fs_dir())
                                .is_some_and(|p| p.starts_with(&drive_path))
                        })
                        .collect();
                    for tile in tabs_on_drive {
                        self.navigate(tile, fallback_dir.clone());
                    }
                    cx.spawn(async move |this, cx| {
                        let res = cx
                            .background_executor()
                            .spawn(
                                async move { atlas_win_space::drive_ops::eject_drive(&drive_path) },
                            )
                            .await;
                        let _ = this.update(cx, |app, cx| {
                            match res {
                                Ok(()) => {
                                    atlas_core::fs::mounts::warm_drives(crate::ui_wake::redraw);
                                    app.toast_info(
                                        rust_i18n::t!("toast_drive_ejected", drive = drive_label)
                                            .into_owned(),
                                    );
                                }
                                Err(EjectError::InUse) => app.toast_error(
                                    rust_i18n::t!("drive_in_use", drive = drive_label).into_owned(),
                                ),
                                Err(EjectError::Failed(code)) => app.toast_error(
                                    rust_i18n::t!(
                                        "drive_eject_failed",
                                        drive = drive_label,
                                        code = code
                                    )
                                    .into_owned(),
                                ),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            #[cfg(windows)]
            AtlasCmd::FormatDrive => {
                if let [path] = menu_paths.as_slice() {
                    let owner = self.hwnd.unwrap_or(0);
                    if !atlas_win_space::drive_ops::format_drive(owner, path) {
                        let drive = crate::ui::humanize::folder_name(path);
                        self.toast_error(
                            rust_i18n::t!("drive_format_failed", drive = drive).into_owned(),
                        );
                    }
                }
            }
            AtlasCmd::ProtectFolder => {
                if let [path] = menu_paths.as_slice() {
                    self.request_vault(path.clone(), crate::app::vault::Phase::Create);
                }
            }
            AtlasCmd::UnlockFolder => {
                if let Some(path) = menu_paths.first() {
                    self.try_open_vault(path);
                }
            }
            AtlasCmd::SetFolderIcon => {
                if let [folder] = menu_paths.as_slice() {
                    let folder = folder.clone();
                    cx.spawn(async move |this, cx| {
                        let picked = rfd::AsyncFileDialog::new()
                            .add_filter(
                                rust_i18n::t!("ctx_icon_files"),
                                &["png", "ico", "svg", "webp", "jpg", "jpeg"],
                            )
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf());
                        let Some(icon_path) = picked else {
                            return;
                        };
                        let _ = this.update(cx, |this, cx| {
                            this.state
                                .settings
                                .set_custom_folder_icon(&folder, Some(icon_path.clone()));
                            atlas_core::util::config::save_settings(&this.state.settings);
                            this.thumb_textures.remove(&icon_path);
                            this.request_thumbnail(&icon_path);
                            this.notify_all_panes(cx);
                        });
                    })
                    .detach();
                }
            }
            AtlasCmd::ResetFolderIcon => {
                if let [folder] = menu_paths.as_slice() {
                    self.state.settings.set_custom_folder_icon(folder, None);
                    atlas_core::util::config::save_settings(&self.state.settings);
                    self.notify_all_panes(cx);
                }
            }
            AtlasCmd::ExtractHere => {
                self.process_actions(vec![Action::ExtractArchiveHere(menu_paths)]);
            }
            AtlasCmd::ExtractToFolder => {
                self.process_actions(vec![Action::ExtractArchiveToSubfolder(menu_paths)]);
            }
            AtlasCmd::ExtractTo => {
                self.process_actions(vec![Action::ExtractArchiveToDialog(menu_paths)]);
            }
            AtlasCmd::Convert => self.open_converter_for(menu_paths),
            AtlasCmd::Compress => {
                self.process_actions(vec![Action::CompressToZip(menu_paths)]);
            }
            AtlasCmd::Open => match (menu_paths.as_slice(), &folder) {
                ([path], _) if atlas_core::cleanup::is_drive_root(path) => {
                    self.navigate(self.state.focused_tile, path.clone());
                }
                (_, Some(path)) if aside => {
                    self.navigate(self.state.focused_tile, path.clone());
                }
                _ => self.open_cursor(),
            },
            AtlasCmd::Rename => self.process_actions(vec![Action::RenameFocused]),
            AtlasCmd::Copy | AtlasCmd::Cut if aside => {
                self.set_clipboard(menu_paths, cmd == AtlasCmd::Cut);
            }
            AtlasCmd::Copy => self.process_actions(vec![Action::Copy(menu_paths)]),
            AtlasCmd::Cut => self.process_actions(vec![Action::Cut(menu_paths)]),
            AtlasCmd::Paste => match folder {
                Some(dest) => self.process_actions(vec![Action::Paste { dest }]),
                // A cloud folder has no path of its own.
                None if menu_paths.is_empty() => self.paste_focused(),
                None => {}
            },
            #[cfg(any(windows, target_os = "linux"))]
            AtlasCmd::PasteShortcut => {
                if let Some(dest) = folder {
                    self.paste_shortcuts_to(dest);
                }
            }
            AtlasCmd::PasteSymlink => {
                if let Some(dest) = folder {
                    self.paste_symlinks_to(dest);
                }
            }
            AtlasCmd::Trash | AtlasCmd::DeletePerm if aside => {
                self.delete_files(menu_paths, cmd == AtlasCmd::Trash);
            }
            AtlasCmd::Trash | AtlasCmd::DeletePerm => {
                self.process_actions(vec![Action::Delete {
                    paths: menu_paths,
                    to_trash: cmd == AtlasCmd::Trash,
                }]);
            }
            AtlasCmd::Restore => {
                self.restore_selected_from_recycle_bin();
            }
            AtlasCmd::Properties => {
                self.open_properties(menu_paths);
            }
            AtlasCmd::SelectAll => {
                self.process_actions(vec![Action::SelectAll]);
            }
            AtlasCmd::NewFolder => match folder {
                Some(dir) => self.create_in(dir, true),
                None => self.process_actions(vec![Action::CreateFolderFocused]),
            },
            AtlasCmd::NewFile => match folder {
                Some(dir) => self.create_in(dir, false),
                None => self.process_actions(vec![Action::CreateFileFocused]),
            },
            AtlasCmd::OpenTerminal => {
                if let Some(dir) = folder {
                    self.process_actions(vec![Action::OpenTerminal { dir }]);
                }
            }
            AtlasCmd::Refresh => {
                self.process_actions(vec![Action::Refresh(self.state.focused_tile)]);
            }
        }
        cx.notify();
    }

    /// Run a shell item through the worker; the menu closes at once.
    fn run_ctx_native(&mut self, id: u32, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if let Some(m) = self.ctx_menu.as_ref() {
            if m.stale {
                // Cached guess: ids are not live yet; run by title on `Built`.
                let hit = m
                    .native
                    .iter()
                    .find(|i| i.id == id && matches!(i.kind, UiItemKind::Normal));
                match hit {
                    Some(item) => {
                        self.ctx_native.pending =
                            Some((m.menu_id, item.title.clone(), m.screen_pt));
                    }
                    None => return, // nested leaf: wait for the real menu
                }
            } else if let Some(handle) = &self.shell_menu {
                handle.send(crate::shell_menu::ShellMenuRequest::Invoke {
                    id: m.menu_id,
                    item_id: id,
                    screen_pt: m.screen_pt,
                });
            }
        }
        #[cfg(not(windows))]
        let _ = id;
        // Visually close now; the worker frees its COM objects on InvokeDone.
        self.ctx_menu = None;
        cx.notify();
    }
}

fn checked(on: bool) -> Glyph {
    if on {
        Glyph::Check
    } else {
        Glyph::None
    }
}

#[cfg(windows)]
fn create_failed(name: &str, error: &impl std::fmt::Display) -> String {
    rust_i18n::t!("ctx_create_failed", name = name, error = error).into_owned()
}

/// Remove leading, trailing, and consecutive separators so no orphaned
/// dividers appear when a context-menu section is empty.
fn sanitize_separators(rows: Vec<CtxItem>) -> Vec<CtxItem> {
    let line = |row: Option<&CtxItem>| row.is_none_or(|row| matches!(row.act, CtxAct::Separator));
    let mut out: Vec<CtxItem> = Vec::with_capacity(rows.len());
    for row in rows {
        if !(line(Some(&row)) && line(out.last())) {
            out.push(row);
        }
    }
    if !out.is_empty() && line(out.last()) {
        out.pop();
    }
    out
}

/// Work item for the dedicated Properties thread.
#[cfg(windows)]
enum PropertiesRequest {
    Path(PathBuf),
    Multi(Vec<PathBuf>),
    ThisPc,
    RecycleBin,
}

/// Queue a Properties sheet on a dedicated STA thread with its own perpetual
/// message pump. Never open it on the gpui thread: `ShellExecuteExW` and
/// `SHMultiFileProperties` pump messages while building the sheet, which
/// re-enters gpui's foreground tasks while the App is already borrowed
/// (`BorrowMutError` inside a wndproc → process abort). The pump also keeps the
/// modeless sheet alive after the call returns.
#[cfg(windows)]
#[allow(unsafe_code)]
fn queue_properties(request: PropertiesRequest) {
    use std::sync::mpsc::{Sender, TryRecvError};
    use std::sync::{Mutex, OnceLock};
    static TX: OnceLock<Mutex<Sender<PropertiesRequest>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<PropertiesRequest>();
        let spawned = std::thread::Builder::new()
            .name("atlas-properties".into())
            .spawn(move || unsafe {
                use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
                use windows::Win32::UI::WindowsAndMessaging::{
                    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage,
                    MSG, PM_REMOVE, QS_ALLINPUT,
                };
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let mut msg = MSG::default();
                loop {
                    loop {
                        match rx.try_recv() {
                            Ok(PropertiesRequest::Path(path)) => shell_properties(&path),
                            Ok(PropertiesRequest::Multi(paths)) => multi_properties(&paths),
                            Ok(PropertiesRequest::ThisPc) => {
                                shell_properties_raw("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
                            }
                            Ok(PropertiesRequest::RecycleBin) => {
                                shell_properties_raw("::{645FF040-5081-101B-9F08-00AA002F954E}");
                            }
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => return,
                        }
                    }
                    let _ = MsgWaitForMultipleObjects(None, false, 50, QS_ALLINPUT);
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "could not start properties thread");
        }
        Mutex::new(tx)
    });
    if let Some(tx) = tx.lock().or_else(atlas_model::sync::recover).ok() {
        let _ = tx.send(request);
    }
}

/// `ShellExecuteExW` "properties" verb. Runs on the Properties thread only.
#[cfg(windows)]
#[allow(unsafe_code)]
fn shell_properties_raw(target: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;

    let verb: Vec<u16> = "properties\0".encode_utf16().collect();
    let file: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOW.0,
        ..Default::default()
    };
    unsafe {
        let _ = ShellExecuteExW(&mut info);
    }
}

#[cfg(windows)]
fn shell_properties(path: &std::path::Path) {
    shell_properties_raw(&path.to_string_lossy());
}

/// Combined sheet for a multi-select (`SHMultiFileProperties`, as Explorer).
/// Falls back to one sheet per path when the data object can't be built.
#[cfg(windows)]
#[allow(unsafe_code)]
fn multi_properties(paths: &[PathBuf]) {
    use crate::dnd::windows::data_object::AtlasDataObject;
    use std::sync::atomic::AtomicU32;
    use windows::Win32::System::Ole::DROPEFFECT_COPY;
    use windows::Win32::UI::Shell::SHMultiFileProperties;

    let data_obj = AtlasDataObject::new(paths, DROPEFFECT_COPY, Arc::new(AtomicU32::new(0)));
    let ok = data_obj.is_some_and(|obj| unsafe { SHMultiFileProperties(&obj, 0).is_ok() });
    if !ok {
        for path in paths {
            shell_properties(path);
        }
    }
}

/// Open the native shell Properties dialog for `path` (any file system object).
/// No-op on non-Windows.
pub(crate) fn show_properties(path: &std::path::Path) {
    #[cfg(windows)]
    queue_properties(PropertiesRequest::Path(path.to_path_buf()));
    #[cfg(not(windows))]
    let _ = path;
}

/// Open the shell Properties dialog for "This PC".
pub(crate) fn show_this_pc_properties() {
    #[cfg(windows)]
    queue_properties(PropertiesRequest::ThisPc);
}

/// Open the native shell Properties dialog for the Recycle Bin.
pub(crate) fn show_recycle_bin_properties() {
    #[cfg(windows)]
    queue_properties(PropertiesRequest::RecycleBin);
}

/// Open the combined native Properties dialog for several paths at once.
/// No-op on non-Windows.
pub(crate) fn show_properties_multi(paths: &[PathBuf]) {
    #[cfg(windows)]
    queue_properties(PropertiesRequest::Multi(paths.to_vec()));
    #[cfg(not(windows))]
    let _ = paths;
}

/// Rank `titles` against `query` (best first). Letters scattered in a title only count when
/// no title holds the words as typed.
fn rank_titles(query: &str, titles: &[String]) -> Vec<usize> {
    let mut scorer = atlas_core::search::fuzzy::FuzzyScorer::new();
    // In lower case, or nucleo 0.3 looks for "7-z" in vain in "7-Zip".
    let query = query.to_lowercase();
    let titles: Vec<String> = titles.iter().map(|title| title.to_lowercase()).collect();
    let mut rank = |query: &str| scorer.rank(query, titles.iter().map(String::as_str));
    let words: Vec<String> = query.split_whitespace().map(|w| format!("'{w}")).collect();
    let typed = rank(&words.join(" "));
    if typed.is_empty() {
        rank(&query)
    } else {
        typed
    }
}

/// True when a native shell item is Explorer's built-in "New" submenu (replaced by
/// Atlas's own `NEW_GROUP`: empty file and ShellNew templates).
#[cfg(windows)]
fn native_new_submenu(item: &UiNativeItem) -> bool {
    if !matches!(item.kind, UiItemKind::Submenu { .. }) {
        return false;
    }
    if item
        .verb
        .as_deref()
        .is_some_and(|v| v.eq_ignore_ascii_case("new"))
    {
        return true;
    }
    let label = item.title.replace('&', "").trim().to_lowercase();
    matches!(
        label.as_str(),
        "new" | "nuevo" | "neu" | "nouveau" | "nuovo" | "novo"
    )
}

/// One level of shell items as rows.
fn native_rows(items: &[UiNativeItem]) -> Vec<CtxItem> {
    items
        .iter()
        .map(|item| {
            let act = match item.kind {
                UiItemKind::Separator => return CtxItem::separator(),
                UiItemKind::Normal => CtxAct::Native(item.id),
                UiItemKind::Submenu { .. } => CtxAct::Submenu(item.id),
            };
            let glyph = item.icon.clone().map_or(Glyph::None, Glyph::Image);
            let empty = matches!(
                &item.kind,
                UiItemKind::Submenu { children: Some(rows) } if rows.is_empty()
            );
            CtxItem::new(act, glyph, item.title.clone()).enabled_if(!item.disabled && !empty)
        })
        .collect()
}

/// First shell item, at any depth, that `wanted` accepts.
fn find_native<'a>(
    items: &'a [UiNativeItem],
    wanted: &dyn Fn(&UiNativeItem) -> bool,
) -> Option<&'a UiNativeItem> {
    items.iter().find_map(|item| {
        if wanted(item) {
            return Some(item);
        }
        match &item.kind {
            UiItemKind::Submenu {
                children: Some(children),
            } => find_native(children, wanted),
            _ => None,
        }
    })
}

/// Place freshly-expanded children under submenu `id` (depth ≥ 2 lazy path).
/// `slot` is taken once the target is found, so recursion stops cleanly.
#[cfg(windows)]
fn fill_submenu(items: &mut [UiNativeItem], id: u32, slot: &mut Option<Vec<UiNativeItem>>) {
    for it in items.iter_mut() {
        if let UiItemKind::Submenu { children } = &mut it.kind {
            if it.id == id {
                *children = slot.take();
                return;
            }
            if let Some(ch) = children {
                fill_submenu(ch, id, slot);
                if slot.is_none() {
                    return;
                }
            }
        }
    }
}

/// Capture the cursor position in physical screen pixels (for `ptInvoke`).
#[cfg(windows)]
#[allow(unsafe_code)]
fn cursor_screen_pos() -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

#[cfg(not(windows))]
fn cursor_screen_pos() -> (i32, i32) {
    (0, 0)
}

/// Identify the native action already supplied by Atlas's selection menu.
#[cfg(windows)]
fn native_properties_item(item: &crate::shell_menu::NativeMenuItem) -> bool {
    if !matches!(item.kind, crate::shell_menu::NativeItemKind::Normal) {
        return false;
    }
    if let Some(verb) = &item.verb {
        return verb.eq_ignore_ascii_case("properties");
    }
    // Some shell handlers do not expose a canonical verb. Only accept exact
    // system labels; application-specific commands must remain available.
    ["properties", "propiedades", "propriétés"]
        .iter()
        .any(|title| item.title.eq_ignore_ascii_case(title))
}

/// Convert worker `NativeMenuItem`s (with `RawIcon`) to UI items whose icons are
/// GPU textures. Recurses into eagerly-loaded submenu children.
#[cfg(windows)]
fn native_items_to_ui(items: Vec<crate::shell_menu::NativeMenuItem>) -> Vec<UiNativeItem> {
    use crate::shell_menu::NativeItemKind;
    items
        .into_iter()
        .map(|it| {
            let icon = it.icon.and_then(raw_icon_to_texture);
            let kind = match it.kind {
                NativeItemKind::Normal => UiItemKind::Normal,
                NativeItemKind::Separator => UiItemKind::Separator,
                NativeItemKind::Submenu { children } => UiItemKind::Submenu {
                    children: children.map(native_items_to_ui),
                },
            };
            UiNativeItem {
                id: it.id,
                title: it.title,
                verb: it.verb,
                icon,
                kind,
                disabled: it.disabled,
            }
        })
        .collect()
}

/// `RawIcon` (straight RGBA) → `RenderImage` (gpui expects BGRA, so swap R↔B).
#[cfg(windows)]
fn raw_icon_to_texture(raw: crate::shell_menu::RawIcon) -> Option<Arc<RenderImage>> {
    let mut bytes = raw.rgba;
    for px in bytes.chunks_exact_mut(4) {
        px.swap(0, 2); // RGBA → BGRA
    }
    let buf = image::RgbaImage::from_raw(raw.w, raw.h, bytes)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_group_checks_the_current_column_and_direction() {
        let current = (SortColumn::Modified, SortDir::Desc);
        let checked: Vec<_> = SORT_CHOICES
            .into_iter()
            .filter(|choice| choice.is_active(&current))
            .collect();
        assert_eq!(
            checked,
            [
                SortChoice::Column(SortColumn::Modified),
                SortChoice::Dir(SortDir::Desc)
            ]
        );
        // Kind and Extension both read as "Type".
        assert!(SortChoice::Column(SortColumn::Extension)
            .is_active(&(SortColumn::Extension, SortDir::Asc)));
    }

    #[test]
    fn view_presets_round_trip_and_snap_grid_sizes() {
        for preset in VIEW_PRESETS {
            let size = preset.thumbnail_size().unwrap_or(128.0);
            assert_eq!(ViewPreset::current(&preset.view_mode(), size), *preset);
        }
        assert_eq!(
            ViewPreset::current(&ViewMode::Grid, 128.0),
            ViewPreset::IconsLarge
        );
        assert_eq!(
            ViewPreset::current(&ViewMode::Grid, 384.0),
            ViewPreset::IconsXl
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_properties_identity_preserves_application_commands_and_submenus() {
        use crate::shell_menu::{NativeItemKind, NativeMenuItem};
        let item = |title: &str, verb: Option<&str>, kind| NativeMenuItem {
            id: 42,
            title: title.into(),
            verb: verb.map(str::to_owned),
            icon: None,
            kind,
            disabled: false,
            is_default: false,
        };
        for (title, verb) in [
            ("Properties", None),
            ("Propiedades", None),
            ("Propriétés", None),
            ("Localized", Some("PROPERTIES")),
        ] {
            assert!(native_properties_item(&item(
                title,
                verb,
                NativeItemKind::Normal
            )));
        }
        for (title, verb) in [
            ("Image properties", None),
            ("Properties", Some("app.properties")),
            ("WinRAR", None),
        ] {
            assert!(!native_properties_item(&item(
                title,
                verb,
                NativeItemKind::Normal
            )));
        }
        assert!(!native_properties_item(&item(
            "Properties",
            None,
            NativeItemKind::Submenu { children: None }
        )));
    }

    #[test]
    fn every_atlas_menu_command_uses_the_palette_binding_registry() {
        use AtlasCmd::*;
        for cmd in [
            Open,
            Convert,
            Compress,
            Rename,
            Copy,
            Cut,
            Paste,
            Trash,
            DeletePerm,
            Properties,
            Restore,
            NewFile,
            NewFolder,
            OpenTerminal,
            Refresh,
            SelectAll,
        ] {
            assert!(
                crate::input::commands::command_remappable(cmd.command_id()),
                "{}",
                cmd.command_id()
            );
        }
    }

    #[test]
    fn filter_prefers_words_as_typed_to_scattered_letters() {
        let titles = [
            "Aplicación 1",
            "Copier",
            "Étiquettes",
            "Mettre à la corbeille",
        ];
        let titles = titles.map(String::from);
        let mut found = rank_titles("co", &titles);
        found.sort_unstable();
        assert_eq!(found, [1, 3]);
        assert_eq!(rank_titles("etiq", &titles), [2]);
        assert_eq!(rank_titles("corb la", &titles), [3]);
        assert_eq!(rank_titles("cpr", &titles), [1]);
        assert!(rank_titles("xyz", &titles).is_empty());
        let zip = ["7-Zip Open archive", "7-Zip Ajouter à l'archive…"].map(String::from);
        assert_eq!(rank_titles("7-z", &zip).len(), 2);
    }

    #[test]
    fn separators_never_lead_trail_or_double() {
        let row = || CtxItem::new(CtxAct::Native(1), Glyph::None, "row");
        let line = CtxItem::separator;
        let kept = sanitize_separators(vec![line(), row(), line(), line(), row(), line()]);
        let lines: Vec<bool> = kept
            .iter()
            .map(|item| matches!(item.act, CtxAct::Separator))
            .collect();
        assert_eq!(lines, [false, true, false]);
        assert!(sanitize_separators(vec![line(), line()]).is_empty());
    }
}
