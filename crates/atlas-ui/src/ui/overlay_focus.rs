//! Overlay focus arbiter — the single authority for "who owns the keyboard this
//! frame". Runs once per frame from `render_overlays`.
//!
//! # The recurring bug this solves
//! Secondary panels (modals, popovers, menus) need to capture keyboard input. The
//! arbiter reassigns focus every frame, so historically **any** new panel that
//! wasn't hand-wired here lost focus on the very next frame (its input died). It
//! also fought gpui-component's own overlays (`Dialog`/`Sheet`/`Popover`), which
//! manage focus themselves — the arbiter would yank focus back to the root.
//!
//! # The engine: two layers
//! 1. **Yield to gpui-component.** If a gpui-component `Dialog`/`Sheet` is active,
//!    the arbiter does nothing and lets the library own focus. This is why the
//!    **official way to add a modal/popover that captures input is a
//!    gpui-component `Dialog`/`Popover`** — it Just Works, no wiring here.
//! 2. **Claim resolver for the app's own overlays** ([`App::overlay_focus_target`]):
//!    a single, ordered place that maps app state → the focus handle that should
//!    own the keyboard. Adding a bespoke overlay = one arm here (not a branch
//!    scattered across the codebase). If no claim is active, focus returns to the
//!    root so pane keyboard-nav works.
//!
//! # Adding a new overlay
//! 1. Add a variant to [`OverlayClaim`].
//! 2. Add the state check in [`App::active_claim`] (detection, priority order).
//! 3. Add the focus-handle arm in [`App::overlay_focus_target`] (resolution).
//! That's it — `modal_overlay_active` and `sync_overlay_focus` update automatically.

use crate::app::App;
use gpui::{Context, FocusHandle, Focusable, Window};
use gpui_component::input::Position;
use gpui_component::menu::in_popup_menu;
use gpui_component::WindowExt;

/// Which of the app's bespoke overlays currently claims the keyboard.
///
/// This enum is the single source of truth shared by `modal_overlay_active` (pure
/// state check) and `overlay_focus_target` (focus-handle resolution). Adding a new
/// overlay requires only: one new variant + one arm in each of those two places.
#[derive(Debug, Clone, Copy)]
pub(crate) enum OverlayClaim {
    DiskCleanup,
    Vault,
    Converter,
    TagPicker,
    TypeFilter,
    BreadcrumbMenu,
    CtxMenu,
    GotoBar,
    Commands,
    ExtPalette,
    ExtPrompt,
    ExtManager,
    Settings,
    BatchRename,
    RenamingProfile,
    GettingStarted,
    CreatingTag,
    #[cfg(feature = "provider-host")]
    CloudAdd,
    #[cfg(feature = "provider-host")]
    CloudRename,
    QuickLook,
    /// Questions, transfer conflict and properties: no field asks for the keyboard first.
    TextlessModal,
    InlineRename,
    SearchFilter,
}

impl App {
    /// First active overlay claim, in focus-priority order. Pure state read — no
    /// window or cx required. Used by both `modal_overlay_active` and
    /// `overlay_focus_target` so they can never desync.
    pub(crate) fn active_claim(&self) -> Option<OverlayClaim> {
        if self.question.is_some() {
            return Some(OverlayClaim::TextlessModal);
        }
        if self.vault.is_some() {
            return Some(OverlayClaim::Vault);
        }
        if self.cleanup_panel.is_some() {
            return Some(OverlayClaim::DiskCleanup);
        }
        if self.converter.as_ref().is_some_and(|s| s.visible()) {
            return Some(OverlayClaim::Converter);
        }
        if self.tag_picker_menu.is_some() {
            return Some(OverlayClaim::TagPicker);
        }
        if self.type_filter_menu.is_some() {
            return Some(OverlayClaim::TypeFilter);
        }
        if self.breadcrumb_menu.is_some() {
            return Some(OverlayClaim::BreadcrumbMenu);
        }
        if self.ctx_menu.is_some() {
            return Some(OverlayClaim::CtxMenu);
        }
        if self.state.ext.pending.is_some() {
            return Some(OverlayClaim::ExtPrompt);
        }
        let o = &self.state.overlay;
        if o.show_goto_bar {
            return Some(OverlayClaim::GotoBar);
        }
        if o.show_palette {
            return Some(OverlayClaim::Commands);
        }
        if o.show_ext_palette {
            return Some(OverlayClaim::ExtPalette);
        }
        if self.state.ext.show_manager {
            return Some(OverlayClaim::ExtManager);
        }
        if o.show_settings {
            return Some(OverlayClaim::Settings);
        }
        if o.show_guide {
            return Some(OverlayClaim::TextlessModal);
        }
        if self.state.batch_rename.is_some() {
            return Some(OverlayClaim::BatchRename);
        }
        if o.renaming_profile {
            return Some(OverlayClaim::RenamingProfile);
        }
        if o.show_getting_started {
            return Some(OverlayClaim::GettingStarted);
        }
        if self.state.profile_ui.creating_tag {
            return Some(OverlayClaim::CreatingTag);
        }
        #[cfg(feature = "provider-host")]
        if self.state.cloud.show_add_dialog {
            return Some(OverlayClaim::CloudAdd);
        }
        #[cfg(feature = "provider-host")]
        if self.state.cloud.renaming_remote_id.is_some() {
            return Some(OverlayClaim::CloudRename);
        }
        if o.transfer_conflict.is_some() || o.properties.is_some() {
            return Some(OverlayClaim::TextlessModal);
        }
        if self.quick_look_open {
            return Some(OverlayClaim::QuickLook);
        }
        if self.rename_edit.is_some() {
            return Some(OverlayClaim::InlineRename);
        }
        let tile = self.state.focused_tile;
        if self
            .state
            .tab_states
            .get(&tile)
            .is_some_and(|ts| ts.search.active)
        {
            return Some(OverlayClaim::SearchFilter);
        }
        None
    }

    /// THE single source of truth for "is a keyboard-owning overlay open?".
    ///
    /// Used by the window root to swap its key context from `Atlas` to `AtlasModal`.
    /// Derived from `active_claim` so it can never drift out of sync with the focus
    /// resolver.
    pub(crate) fn modal_overlay_active(&self) -> bool {
        self.active_claim().is_some()
    }

    /// A dialog, a palette or a sheet lies over the whole window.
    pub(crate) fn window_covered(&self) -> bool {
        !matches!(
            self.active_claim(),
            None | Some(
                OverlayClaim::TagPicker
                    | OverlayClaim::TypeFilter
                    | OverlayClaim::BreadcrumbMenu
                    | OverlayClaim::CtxMenu
                    | OverlayClaim::InlineRename
                    | OverlayClaim::SearchFilter
            )
        )
    }

    /// A dialog of fields and buttons is in front: Tab and clicks choose which of them has
    /// the keyboard, and nothing typed there may reach the files behind.
    pub(crate) fn dialog_in_front(&self) -> bool {
        match self.active_claim() {
            #[cfg(feature = "provider-host")]
            Some(OverlayClaim::CloudAdd | OverlayClaim::CloudRename) => true,
            Some(
                OverlayClaim::Vault
                | OverlayClaim::DiskCleanup
                | OverlayClaim::GettingStarted
                | OverlayClaim::ExtPrompt
                | OverlayClaim::RenamingProfile
                | OverlayClaim::CreatingTag
                | OverlayClaim::BatchRename
                | OverlayClaim::ExtManager
                | OverlayClaim::TextlessModal,
            ) => true,
            _ => false,
        }
    }

    /// Decide which focus handle should own the keyboard this frame and move focus
    /// to it (only when not already focused, to avoid fighting the cursor).
    pub(crate) fn sync_overlay_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_claim(), Some(OverlayClaim::DiskCleanup)) {
            if let Some(panel) = &self.cleanup_panel {
                if panel.read(cx).focus.contains_focused(window, cx) {
                    return;
                }
            }
        }
        // In these sheets, Tab and clicks choose which control has the keyboard.
        if self.dialog_in_front() || matches!(self.active_claim(), Some(OverlayClaim::QuickLook)) {
            let panel = self.overlay_focus(cx);
            if !panel.is_focused(window) && panel.contains_focused(window, cx) {
                return;
            }
        }
        // Layer 1 — yield to gpui-component overlays (Dialog/Sheet manage focus themselves).
        if window.has_active_dialog(cx) || window.has_active_sheet(cx) {
            return;
        }
        // Layer 2 — resolve the app's own overlay claims.
        let target = self.overlay_focus_target(window, cx);
        if let Some(handle) = target {
            if !handle.is_focused(window) {
                window.focus(&handle, cx);
            }
        } else {
            let root = self.focus_handle.clone();
            if !root.is_focused(window) && !in_popup_menu(window) {
                window.focus(&root, cx);
            }
        }
    }

    /// Resolve the active claim to a concrete focus handle. Driven by `active_claim`
    /// so detection and resolution always agree on which overlay is "the active one".
    fn overlay_focus_target(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FocusHandle> {
        use crate::ui::palette::PaletteKind;
        match self.active_claim()? {
            OverlayClaim::DiskCleanup => self
                .cleanup_panel
                .as_ref()
                .map(|p| p.read(cx).focus.clone()),
            OverlayClaim::Vault => Some(self.vault_focus(window, cx)),
            OverlayClaim::Converter => Some(self.overlay_focus(cx)),
            OverlayClaim::TagPicker => self
                .tag_picker_input
                .as_ref()
                .map(|i| i.read(cx).focus_handle(cx)),
            OverlayClaim::TypeFilter => self
                .type_filter_input
                .as_ref()
                .map(|i| i.read(cx).focus_handle(cx)),
            OverlayClaim::BreadcrumbMenu => self
                .breadcrumb_menu_input
                .as_ref()
                .map(|i| i.read(cx).focus_handle(cx)),
            OverlayClaim::CtxMenu => self.ctx_menu_focus(cx),
            OverlayClaim::GotoBar => {
                let input = self.palette_input_for(PaletteKind::Goto, window, cx);
                Some(input.read(cx).focus_handle(cx))
            }
            OverlayClaim::Commands => {
                let input = self.palette_input_for(PaletteKind::Commands, window, cx);
                Some(input.read(cx).focus_handle(cx))
            }
            OverlayClaim::ExtPalette => {
                let input = self.palette_input_for(PaletteKind::Ext, window, cx);
                Some(input.read(cx).focus_handle(cx))
            }
            OverlayClaim::ExtPrompt => {
                self.ensure_ext_prompt_inputs(window, cx);
                match self.ext_prompt_inputs.first() {
                    Some(input) => Some(input.read(cx).focus_handle(cx)),
                    None => Some(self.overlay_focus(cx)),
                }
            }
            OverlayClaim::ExtManager => Some(self.ext_manager_focus_handle(window, cx)),
            OverlayClaim::Settings => Some(self.settings_focus_handle(window, cx)),
            OverlayClaim::BatchRename => Some(self.batch_rename_focus(window, cx)),
            OverlayClaim::RenamingProfile => Some(self.rename_profile_focus(window, cx)),
            OverlayClaim::GettingStarted => {
                if self.state.overlay.getting_started_step
                    == crate::ui::overlays::SETUP_PROFILE_STEP
                {
                    Some(self.getting_started_profile_focus(window, cx))
                } else {
                    Some(self.overlay_focus(cx))
                }
            }
            OverlayClaim::CreatingTag => Some(self.create_tag_focus(window, cx)),
            #[cfg(feature = "provider-host")]
            OverlayClaim::CloudAdd => Some(self.cloud_add_focus(window, cx)),
            #[cfg(feature = "provider-host")]
            OverlayClaim::CloudRename => Some(self.rename_remote_focus(window, cx)),
            OverlayClaim::QuickLook | OverlayClaim::TextlessModal => Some(self.overlay_focus(cx)),
            OverlayClaim::InlineRename => {
                // Cursor-positioning side-effect fires once (initial_select_chars is taken).
                let pending = self.rename_edit.as_mut().and_then(|edit| {
                    edit.initial_select_chars
                        .take()
                        .map(|chars| (edit.input.clone(), chars))
                });
                if let Some((input, chars)) = pending {
                    input.update(cx, |state, cx| {
                        state.set_cursor_position(Position::new(0, chars), window, cx);
                        state.select_leading(chars, cx);
                    });
                }
                self.rename_edit
                    .as_ref()
                    .map(|edit| edit.input.read(cx).focus_handle(cx))
            }
            OverlayClaim::SearchFilter => {
                let tile = self.state.focused_tile;
                self.search_inputs
                    .get(&tile)
                    .map(|input| input.read(cx).focus_handle(cx))
            }
        }
    }

    /// A neutral focus handle for text-less modals (so they own the keyboard for
    /// Esc/button handling without an input field stealing it).
    pub(crate) fn overlay_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.overlay_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Ensure the extension-manager search input exists and return its focus handle.
    pub(crate) fn ext_manager_focus_handle(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if self.ext_manager_input.is_none() {
            self.ext_manager_input = Some(crate::ui::text_input::single_line(
                window,
                cx,
                rust_i18n::t!("ext_manager_search").as_ref(),
                "",
            ));
        }
        // An extension's page has no search field.
        match &self.ext_manager_input {
            Some(input) if self.state.ext.details.is_none() => input.read(cx).focus_handle(cx),
            _ => self.overlay_focus(cx),
        }
    }

    pub(crate) fn settings_focus_handle(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        // Recording a shortcut: keys must reach the root capture handler, not
        // be typed into (or resolved as actions by) the search field.
        if self.command_shortcut_capture.is_some() {
            return self.overlay_focus(cx);
        }
        let search = self.settings_search_input(window, cx);
        let ui = &self.settings_ui;
        // An open list or sub-page with a field of its own is searched first; once the
        // user is in another field of the sheet, leave them there.
        let own = ui.drill.as_ref().and_then(|drill| drill.input.as_ref());
        let hex = ui.color.as_ref().map(|color| &color.input);
        let name = ui.name_input();
        let handles = [own, Some(&search), hex, name]
            .map(|input| input.map(|input| input.read(cx).focus_handle(cx)));
        let focused = handles
            .iter()
            .flatten()
            .find(|handle| handle.is_focused(window));
        focused
            .or_else(|| handles.iter().flatten().next())
            .cloned()
            .unwrap_or_else(|| self.overlay_focus(cx))
    }
}
