//! File-view renderers split out of `root.rs` by view mode.
use crate::app::App;
use crate::ui::icons::AtlasIcon;
use crate::ui::root::{ctrl_scroll, DraggedFiles};
use atlas_model::location::Location;
use atlas_model::pane::TabId;
use atlas_model::tab::LoadState;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{Div, Entity, MouseButton, MouseDownEvent, Stateful, Window};
use std::path::PathBuf;

#[cfg(feature = "ui-lab")]
pub mod chrome_diagnostic;
#[cfg(all(feature = "ui-lab", feature = "provider-host"))]
pub mod cloud_diagnostic;
pub mod details;
pub mod details_dg;
pub mod details_element;
pub mod details_header_element;
pub mod grid_dg;
pub mod list_dg;
pub mod miller_dg;
mod rename;
mod row;
#[cfg(feature = "ui-lab")]
pub mod selection_diagnostic;
pub mod tabs_bar_element;
pub(crate) mod transition;
pub mod tree_dg;
#[cfg(feature = "ui-lab")]
pub use transition::diagnostic as view_controls_diagnostic;

pub(super) fn on_pane_rubber_mouse_down(
    view: &Entity<App>,
    pane_id: TabId,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
    let rubber_view = view.clone();
    move |ev, _window, cx| {
        rubber_view.update(cx, |this, cx| {
            this.selection_left_mouse_down(
                crate::app::RubberTarget::Pane(pane_id),
                None,
                ev.position,
                ev.modifiers.shift,
                ev.modifiers.control || ev.modifiers.platform,
                ev.click_count,
                cx,
            );
        });
        cx.stop_propagation();
    }
}

/// Shared empty-space / background interactions for a pane container, applied
/// identically by every view renderer (grid, list, details, miller):
/// - Left mousedown: commit any in-flight rename, start rubber-band selection
///   (Miller columns route through their own selection target).
/// - Right mousedown: background context menu for filesystem locations.
/// - Drops on empty space: routed through `drop_files_on_pane` (which handles
///   Directory/Tag/RecycleBin/Archive/Remote semantics centrally).
/// - Click: focus the pane. Scroll: ctrl-wheel zoom.
pub(super) fn pane_background_interactions(
    el: Stateful<Div>,
    view: &Entity<App>,
    pane_id: TabId,
) -> Stateful<Div> {
    let menu_view = view.clone();
    let drop_view = view.clone();
    let drop_ext_view = view.clone();
    let focus_view = view.clone();
    let scroll_view = view.clone();
    el.on_mouse_down(MouseButton::Left, on_pane_rubber_mouse_down(view, pane_id))
        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            let pos = ev.position;
            menu_view.update(cx, |this, cx| {
                if let Some(path) = this
                    .tab_data_for(pane_id)
                    .and_then(|t| t.location.fs_dir().map(|p| p.to_path_buf()))
                {
                    this.activate_tab(pane_id);
                    this.open_background_ctx_menu(Some(path), pos, window, cx);
                    cx.notify();
                }
            });
        })
        .on_drop::<DraggedFiles>(move |d, window, cx| {
            let paths = d.paths.clone();
            let pos = window.mouse_position();
            drop_view.update(cx, |this, cx| {
                if let Some(command) =
                    this.drag_hover_drop_command_at(f32::from(pos.x), f32::from(pos.y))
                {
                    this.execute_drag_hover_drop_command(command, paths, true);
                } else {
                    this.drop_files_on_pane(pane_id, paths, false);
                }
                cx.notify();
            });
        })
        .on_drop::<gpui::ExternalPaths>(move |paths, window, cx| {
            let paths = paths.paths().to_vec();
            let pos = window.mouse_position();
            drop_ext_view.update(cx, |this, cx| {
                if let Some(command) =
                    this.drag_hover_drop_command_at(f32::from(pos.x), f32::from(pos.y))
                {
                    this.execute_drag_hover_drop_command(command, paths, false);
                } else {
                    this.drop_files_on_pane(pane_id, paths, true);
                }
                cx.notify();
            });
        })
        .on_click(move |_ev, _window, cx| {
            focus_view.update(cx, |this, cx| {
                this.activate_tab(pane_id);
                cx.notify();
            });
        })
        .on_scroll_wheel(move |ev, window, cx| ctrl_scroll(ev, pane_id, &scroll_view, window, cx))
}

pub(super) fn should_suppress_loading(location: &Location) -> bool {
    matches!(location, Location::Directory(_))
}

impl App {
    /// Tree indexes refer to expanded visible rows rather than flat entries.
    /// Keep its activation behavior here while sharing the selection model and
    /// the pane's single rubber-band motor with every other view.
    pub(crate) fn tree_entry_left_mouse_down(
        &mut self,
        pane: TabId,
        index: usize,
        path: PathBuf,
        is_dir: bool,
        pos: gpui::Point<gpui::Pixels>,
        shift: bool,
        ctrl: bool,
        click_count: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_folder_click = None;
        if self.suppress_navigation_double_click(pane, pos, click_count) {
            return;
        }
        if self.rename_edit.is_some() {
            self.commit_rename(cx);
        }
        if self.ctx_menu.is_some() {
            return;
        }
        self.activate_tab(pane);
        if self
            .state
            .settings
            .single_click_opens_folder(is_dir, click_count, shift || ctrl)
        {
            self.queue_tree_folder_click(pane, index, path, pos);
        } else if click_count >= 2 && !shift && !ctrl {
            if is_dir {
                self.navigate_entry(pane, path);
            } else {
                let archive_root = self
                    .state
                    .tab_states
                    .get(&pane)
                    .and_then(|tab| {
                        tab.visible_tree_rows_snapshot()
                            .get(index)
                            .map(|row| row.0.archive_root())
                    })
                    .flatten();
                self.activate_file_path(pane, path, archive_root);
            }
        } else {
            let selected = self
                .state
                .tab_states
                .get(&pane)
                .is_some_and(|tab| tab.selection.selected.contains(&index));
            let selected_click = selected
                && self
                    .state
                    .tab_states
                    .get(&pane)
                    .is_some_and(|tab| tab.selection.selected.len() > 1);
            if (!selected || selected_click) && !shift && !ctrl {
                self.begin_rubber(pane, pos, false);
                if selected_click {
                    if let Some(r) = self.rubber.as_mut() {
                        r.selected_click = Some(index);
                    }
                }
            }
            if let Some(tab) = self.state.tab_states.get_mut(&pane) {
                let sole = selected && tab.selection.selected.len() == 1;
                let slow = tab.selection.slow_rename_click(
                    index,
                    std::time::Instant::now(),
                    !shift && !ctrl,
                );
                if slow && sole {
                    self.pending_rename = Some((pane, path, false));
                }
                if !selected || shift || ctrl {
                    let visible: Vec<_> = (0..tab.visible_tree_rows_snapshot().len()).collect();
                    tab.selection.select(index, &visible, shift, ctrl);
                }
            }
        }
        self.notify_pane(pane, cx);
        cx.notify();
    }

    /// What a pane without files shows. Nothing while a local folder is being listed, so
    /// opening one never flashes.
    pub(super) fn empty_state(&self, pane_id: TabId, cx: &gpui::App) -> Option<gpui::AnyElement> {
        let tab = self.state.tab_states.get(&pane_id);
        let is_local_dir = self
            .tab_data_for(pane_id)
            .is_some_and(|tab| should_suppress_loading(&tab.location));
        let hidden = tab.is_some_and(|tab| !tab.entries.is_empty() || tab.has_excluded_items);
        let searching =
            tab.is_some_and(|tab| tab.search.is_filtering() || !tab.filter.trim().is_empty());
        let reason = match tab.map(|tab| &tab.load_state) {
            Some(LoadState::Error(error)) => crate::ui::humanize::reason(error),
            _ => "".into(),
        };
        let (glyph, text) = match tab.map(|tab| &tab.load_state) {
            Some(LoadState::Loading | LoadState::NotLoaded) if is_local_dir => return None,
            Some(LoadState::Loading | LoadState::NotLoaded) => (
                AtlasIcon::Cloud,
                rust_i18n::t!("miller_loading").into_owned(),
            ),
            Some(LoadState::Error(_)) => (
                AtlasIcon::Info,
                rust_i18n::t!("fs_sync_open_err", path = self.pane_title(pane_id)).into_owned(),
            ),
            _ if searching => (
                AtlasIcon::Search,
                rust_i18n::t!("palette_no_results").into_owned(),
            ),
            _ if hidden => (
                AtlasIcon::Eye,
                rust_i18n::t!("view_all_items_hidden").into_owned(),
            ),
            _ => (
                AtlasIcon::FolderOpen,
                rust_i18n::t!("empty_folder").into_owned(),
            ),
        };
        let ink = crate::ui::kit::ink(cx);
        Some(
            gpui_component::v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(crate::ui::rem_px(10.0))
                .p(crate::ui::rem_px(24.0))
                .text_center()
                .text_size(crate::ui::rem_px(13.0))
                .text_color(ink.muted)
                .child(crate::ui::icons::icon(glyph, 40.0, ink.muted.opacity(0.45)))
                .child(
                    gpui_component::v_flex()
                        .items_center()
                        .gap(crate::ui::rem_px(3.0))
                        .when(!reason.is_empty(), |s| {
                            s.child(gpui::div().text_color(ink.fg).child(text.clone()))
                                .child(reason.to_string())
                        })
                        .when(reason.is_empty(), |s| s.child(text)),
                )
                .into_any_element(),
        )
    }
}
