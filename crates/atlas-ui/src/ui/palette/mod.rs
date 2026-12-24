//! Atlas' Spotlight: file search, the command palette and the extension palette.
//!
//! Each of them is described by a [`PaletteSpec`] (built in `specs.rs`): titled sections of
//! rows, and what every row runs. `render.rs` draws them all with one panel and one keyboard
//! model. The query, the selection and the expanded flag live in `atlas-model`'s
//! `FuzzyOverlayState`.

mod render;
mod specs;
pub(crate) use specs::{GotoSnapshot, ShortcutCommand};

use crate::app::App;
use crate::input::action::Action;
use crate::ui::file_icons::FileIconRef;
use crate::ui::icons::AtlasIcon;
use atlas_model::overlay::FuzzyOverlayState;
use gpui::{Keystroke, SharedString};
use std::ops::Range;

/// Resolved to the first row once the current spec has one.
pub(crate) const INITIAL_SELECTION: usize = usize::MAX;

/// What one palette shows for the current query.
pub(crate) struct PaletteSpec {
    pub id: &'static str,
    pub kind: PaletteKind,
    pub sections: Vec<PaletteSection>,
    /// Nobody has answered the query yet: the list on screen stays as it is until then.
    pub waiting: bool,
    /// The rows on screen can be selected and run. A list that waits for the first answer of
    /// another search is only there to look at.
    pub live: bool,
    /// File search only: whether it looks inside the files instead of at their names.
    pub contents: Option<bool>,
    /// Said when there is no row; without it the search row stands alone.
    pub empty_text: Option<SharedString>,
}

impl PaletteSpec {
    pub(crate) fn new(id: &'static str, kind: PaletteKind, sections: Vec<PaletteSection>) -> Self {
        Self {
            id,
            kind,
            sections,
            waiting: false,
            live: true,
            contents: None,
            empty_text: Some(rust_i18n::t!("palette_no_results").into()),
        }
    }
}

/// A group of rows under a small title, or a plain list without one.
pub(crate) struct PaletteSection {
    pub id: &'static str,
    pub title: Option<SharedString>,
    pub items: Vec<PaletteItem>,
}

/// One selectable row.
pub(crate) struct PaletteItem {
    pub icon: Option<AtlasIcon>,
    pub file_icon: Option<FileIconRef>,
    pub title: SharedString,
    /// Where a file lives, under its name. What a command does, beside its title once the
    /// row is selected or the palette is expanded (Tab).
    pub description: Option<SharedString>,
    /// Shown at the right edge of the row.
    pub shortcut: Option<ShortcutHint>,
    /// Secondary actions of the selected row.
    pub buttons: Vec<ItemButton>,
    pub action: Action,
    /// Tab goes in: the query becomes this (a folder path ending in a separator).
    pub expand: Option<SharedString>,
    /// Byte ranges of `title` and `description` the query matched.
    pub highlight: Vec<Range<usize>>,
    pub description_highlight: Vec<Range<usize>>,
}

impl PaletteItem {
    pub(crate) fn new(title: impl Into<SharedString>, action: Action) -> Self {
        Self {
            icon: None,
            file_icon: None,
            title: title.into(),
            description: None,
            shortcut: None,
            buttons: Vec::new(),
            action,
            expand: None,
            highlight: Vec::new(),
            description_highlight: Vec::new(),
        }
    }
}

pub(crate) enum ShortcutHint {
    /// Plain text, such as the value of a setting.
    Label(SharedString),
    /// The keys of a command. A click records new ones; while recording, Delete removes
    /// them and Esc cancels.
    Command {
        id: String,
        keys: Option<Keystroke>,
        recording: bool,
    },
}

/// A small icon button at the right of the selected row.
pub(crate) struct ItemButton {
    pub id: &'static str,
    pub icon: AtlasIcon,
    pub tooltip: SharedString,
    /// The keystroke that does the same, told by the tooltip.
    pub keys: Option<&'static str>,
    pub action: Action,
    pub closes_palette: bool,
}

/// Which `FuzzyOverlayState` and which closing `Action` a palette uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PaletteKind {
    Goto,
    Commands,
    Ext,
}

impl PaletteKind {
    pub(crate) const fn state(self, app: &mut App) -> &mut FuzzyOverlayState {
        match self {
            Self::Goto => &mut app.state.overlay.goto_state,
            Self::Commands => &mut app.state.overlay.palette_state,
            Self::Ext => &mut app.state.overlay.ext_palette_state,
        }
    }

    pub(crate) const fn close_action(self) -> Action {
        match self {
            Self::Goto | Self::Ext => Action::CloseOverlays,
            Self::Commands => Action::ClosePalette,
        }
    }
}
