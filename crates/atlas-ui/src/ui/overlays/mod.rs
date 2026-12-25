//! Phase5 — Overlays as gpui layers (port of the egui overlay modules).
//!
//! Returned as extra absolutely-positioned children of the root `v_flex`, painted
//! above everything via `deferred()` (so they sit over the panes/inspector). Each
//! overlay is a full-window backdrop (click-to-close) plus a centered panel.
//!
//! The fuzzy palettes (goto bar, command palette, ext palette) are built on the
//! unified engine in `ui::palette` and hosted in `ui::palette_host`; this module
//! keeps their thin per-frame entry points plus the non-fuzzy modals:
//!   - `transfer_conflict` — what to do with an item whose name is taken.
//!   - settings — rendered by `ui::settings_palette`.
//!   - `batch_rename` — how, and the names it makes.
//!   - `create_tag`; context menu lives in `ui/root.rs`.
//!   - `confirm` — asks before something is gone for good, in front of everything.
//!   - `activity` — notifications and transfers, in front of the dialogs.

use crate::app::App;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Window};
use std::collections::HashSet;

pub(crate) use getting_started::SETUP_PROFILE_STEP;
pub(crate) use guide::{guide_anchor, ANCHOR_CLOUD, ANCHOR_DRIVES, ANCHOR_TAGS, ANCHOR_VIEWS};

impl App {
    /// Build the overlay layers for the current frame. Empty when nothing is open.
    pub(crate) fn render_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut layers: Vec<AnyElement> = Vec::new();

        // Nothing left to look at: another folder, or the file is gone.
        if self.quick_look_open && self.state.chosen().is_none_or(HashSet::is_empty) {
            self.quick_look_open = false;
        }

        // Route keyboard focus: text overlays focus their native `InputState` (so
        // editing + clipboard work), modals without text use the neutral overlay
        // focus handle, and an active inline rename focuses its row input.
        self.sync_overlay_focus(window, cx);

        layers.extend(self.render_quick_look(window, cx));
        layers.extend(self.converter_layer(cx));

        if self.state.overlay.show_settings {
            layers.push(self.render_settings(cx));
        }
        if self.state.overlay.show_guide {
            layers.push(self.render_guide(window, cx));
        }
        if self.state.overlay.guide_coach.is_some() {
            layers.push(self.render_guide_coach(window, cx));
        }
        if self.state.overlay.show_getting_started {
            layers.push(self.render_getting_started(window, cx));
        }
        if self.state.ext.show_manager {
            layers.push(self.render_ext_manager(window, cx));
        }

        // Each palette is hosted in its own view so the open animation only
        // re-renders the overlay, not App + every file pane.
        // Palettes and prompt dialogs render above full-screen sheets like ExtManager.
        use crate::ui::palette::PaletteKind;
        if self.state.overlay.show_goto_bar {
            layers.push(
                self.ensure_palette_host(PaletteKind::Goto, window, cx)
                    .into_any_element(),
            );
        }
        if self.state.overlay.show_palette {
            layers.push(
                self.ensure_palette_host(PaletteKind::Commands, window, cx)
                    .into_any_element(),
            );
        }
        if self.state.overlay.show_ext_palette {
            layers.push(
                self.ensure_palette_host(PaletteKind::Ext, window, cx)
                    .into_any_element(),
            );
        }
        if self.state.ext.pending.is_some() {
            layers.push(self.render_ext_prompt(window, cx));
        }
        if self.state.overlay.transfer_conflict.is_some() {
            layers.push(self.render_transfer_conflict(window, cx));
        }
        if self.state.overlay.properties.is_some() {
            layers.push(self.render_properties(window, cx));
        }
        if self.state.profile_ui.creating_tag {
            layers.push(self.render_create_tag(window, cx));
        }
        if self.state.batch_rename.is_some() {
            layers.push(self.render_batch_rename(window, cx));
        }
        if self.state.overlay.renaming_profile {
            layers.push(self.render_rename_profile(window, cx));
        }
        #[cfg(feature = "provider-host")]
        if self.state.cloud.show_add_dialog {
            layers.push(self.render_add_cloud(window, cx));
        }
        #[cfg(feature = "provider-host")]
        if self.state.cloud.renaming_remote_id.is_some() {
            layers.push(self.render_rename_remote(window, cx));
        }
        layers.extend(self.render_activity(cx));
        // Details type-filter overlay. Painted below the right-click menu.
        if self.type_filter_menu.is_some() {
            layers.push(self.render_type_filter_layer(window, cx));
        }
        if self.breadcrumb_menu.is_some() {
            layers.push(self.render_breadcrumb_menu_layer(window, cx));
        }
        // Tag-picker overlay (add-tag button of the inspector and of the properties window,
        // above which it has to stay).
        if self.tag_picker_menu.is_some() {
            let picker = self.render_tag_picker_layer(window, cx);
            layers.push(gpui::deferred(picker).into_any_element());
        }
        // Right-click menu (Atlas items + native shell items). Painted last so it
        // sits above the other overlays; it owns the keyboard via the branch in
        // `sync_overlay_focus` above.
        if self.ctx_menu.is_some() {
            layers.push(self.render_ctx_menu_layer(window, cx));
        }
        if self.cleanup_panel.is_some() {
            layers.push(self.render_disk_cleanup(cx));
        }
        if self.vault.is_some() {
            layers.push(self.render_vault(window, cx));
        }
        layers.extend(self.render_question(window, cx));
        layers
    }

    // Overlay focus arbiter (`sync_overlay_focus`, `overlay_focus`) lives in
    // `ui/overlay_focus.rs`.

    // ── palettes (unified engine in `ui::palette`) ───────────────────────────

    /// Dispatch from `PaletteHost` to the right palette layer for this frame.
    pub(crate) fn render_palette_layer(
        &mut self,
        kind: crate::ui::palette::PaletteKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match kind {
            crate::ui::palette::PaletteKind::Goto => self.render_goto_bar(window, cx),
            crate::ui::palette::PaletteKind::Commands => self.render_command_palette(window, cx),
            crate::ui::palette::PaletteKind::Ext => self.render_ext_palette(window, cx),
        }
    }

    fn render_goto_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let kind = crate::ui::palette::PaletteKind::Goto;
        let input = self.palette_input_for(kind, window, cx);
        let changed = self.sync_palette_query(kind, &input, cx);
        // In content mode, re-run the background grep whenever the query changes.
        if changed && self.state.profiles.active().search_in_content {
            self.relaunch_content_search(cx);
        }
        let spec = self.goto_spec(cx);
        self.render_palette_panel(spec, &input, window, cx)
    }

    // ── command palette ──────────────────────────────────────────────────────

    fn render_command_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = crate::ui::palette::PaletteKind::Commands;
        let input = self.palette_input_for(kind, window, cx);
        self.sync_palette_query(kind, &input, cx);
        let spec = self.command_palette_spec(cx);
        self.render_palette_panel(spec, &input, window, cx)
    }

    fn render_ext_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let kind = crate::ui::palette::PaletteKind::Ext;
        let input = self.palette_input_for(kind, window, cx);
        self.sync_palette_query(kind, &input, cx);
        let spec = self.ext_palette_spec();
        self.render_palette_panel(spec, &input, window, cx)
    }

    // ── transfer conflict ──────────────────────────────────────────────────────
}

pub(crate) mod activity;
#[cfg(feature = "provider-host")]
pub(crate) mod add_cloud;
pub(crate) mod batch_rename;
pub(crate) mod confirm;
mod create_tag;
mod ext_manager;
mod ext_prompt;
mod getting_started;
mod guide;
pub(crate) mod legal;
pub(crate) mod mini_window;
mod properties;
pub(crate) mod quick_look;
mod rename_profile;
#[cfg(feature = "provider-host")]
mod rename_remote;
mod scrim;
mod toasts;
mod transfer_conflict;
pub(crate) mod transfers_bar;
mod vault;
