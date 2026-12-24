#![allow(dead_code)] // reason: retained API surface not exercised by every GPUI flow yet
use crate::ops::TransferConflictState;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// Shared state for the fuzzy palettes (goto bar, command palette, ext palette):
/// query text, the highlighted row, and a scroll-into-view request.
/// Framework-neutral — the open-animation origin is recomputed by the renderer,
/// not stored here.
#[derive(Default)]
pub struct FuzzyOverlayState {
    pub query: String,
    pub selected_idx: usize,
    pub scroll_to_selected: bool,
    /// Tab toggle: show every item's description, not just the selected one's.
    pub expanded: bool,
}

impl FuzzyOverlayState {
    pub fn reset(&mut self) {
        self.query.clear();
        self.selected_idx = 0;
        self.scroll_to_selected = false;
        self.expanded = false;
    }
}

/// A single filesystem item's stat data for the [`PropertiesState`] overlay.
/// Read once (synchronously) when the overlay opens — not kept live.
#[derive(Debug, Clone)]
pub struct PropertyRow {
    pub name: String,
    pub path: PathBuf,
    /// Where it was before it went to the Recycle Bin.
    pub origin: Option<PathBuf>,
    pub kind: crate::file_entry::FileKind,
    pub size: Option<u64>,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub link_target: Option<PathBuf>,
    pub error: Option<String>,
    #[cfg(unix)]
    pub permissions: Option<UnixPermissions>,
    pub readonly: bool,
    pub is_symlink: bool,
}

/// Original inode identity and mode, plus the pending rwx edit.
#[cfg(unix)]
#[derive(Debug, Clone)]
pub struct UnixPermissions {
    pub uid: u32,
    pub gid: u32,
    pub device: u64,
    pub inode: u64,
    pub mode: u32,
    pub edited_mode: u32,
}

/// "Properties" window state. Rows are stat'd up front so the overlay doesn't
/// touch the filesystem on every render.
#[derive(Debug, Clone, Default)]
pub struct PropertiesState {
    pub rows: Vec<PropertyRow>,
    /// What the folders among the rows hold, growing while a thread counts it.
    pub content: Option<std::sync::Arc<FolderContent>>,
    pub saving: bool,
}

#[derive(Debug, Default)]
pub struct FolderContent {
    pub bytes: AtomicU64,
    pub items: AtomicU64,
    pub counted: AtomicBool,
    pub cancel: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Error,
    Info,
}

/// A message that shows itself and leaves on its own.
#[derive(Debug, Clone)]
pub struct Toast {
    pub id: u64,
    /// What happened, as a first sentence or line; the rest explains it.
    pub message: String,
    pub kind: ToastKind,
    /// Label of a button, and the page it opens.
    pub link: Option<(String, String)>,
    pub expires_at: Instant,
    /// The pointer rests on it: time stops.
    pub held: bool,
}

impl Toast {
    pub fn new(message: String, kind: ToastKind) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let life = match kind {
            ToastKind::Info => Duration::from_secs(4),
            ToastKind::Error => Duration::from_secs(10),
        };
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            message,
            kind,
            link: None,
            expires_at: Instant::now() + life,
            held: false,
        }
    }

    pub fn alive(&self, now: Instant) -> bool {
        self.held || now < self.expires_at
    }

    /// Nobody loses a message the moment they stop pointing at it.
    pub fn hold(&mut self, held: bool, now: Instant) {
        self.held = held;
        if !held {
            self.expires_at = self.expires_at.max(now + Duration::from_secs(2));
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GuideCoach {
    pub topic: usize,
    /// Index of the step waiting for the user; `== steps` once finished.
    pub step: usize,
    /// Fingerprint of the state the current step watches (`u64::MAX` = capture on next frame).
    pub base: u64,
}

#[derive(Default)]
pub struct OverlayState {
    pub show_goto_bar: bool,
    pub show_palette: bool,
    pub show_settings: bool,
    pub show_getting_started: bool,
    /// Feature guide overlay (task-oriented help) and its selected topic.
    pub show_guide: bool,
    pub guide_topic: usize,
    /// Interactive coach: the guide topic being practised and its current step.
    pub guide_coach: Option<GuideCoach>,
    pub getting_started_step: usize,
    pub goto_state: FuzzyOverlayState,
    pub palette_state: FuzzyOverlayState,
    pub show_ext_palette: bool,
    pub ext_palette_state: FuzzyOverlayState,
    pub ext_palette_items: Vec<String>,
    #[cfg(not(target_arch = "wasm32"))]
    pub ext_palette_reply: Option<std::sync::mpsc::Sender<String>>,
    pub transfer_conflict: Option<TransferConflictState>,
    pub show_analyzer: bool,
    /// The rename-active-profile dialog is open.
    pub renaming_profile: bool,
    /// Messages on screen, oldest first.
    pub op_errors: std::collections::VecDeque<Toast>,
    /// Cross-platform "Properties" overlay (F3 #15). `None` when closed.
    pub properties: Option<PropertiesState>,
}
