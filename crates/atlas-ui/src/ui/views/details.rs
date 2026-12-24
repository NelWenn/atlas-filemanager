//! Details view: `render_pane` (dispatch to every view) and the table itself.

use crate::app::{App, DetailsColumn, RubberTarget};
use crate::ui::drag::FileDragSource as _;
use crate::ui::kit;
use crate::ui::layout_region::{
    layout_region, timed_layout_region, PANE_DETAILS_HEADER_TIMINGS, PANE_VIEWPORT_TIMINGS,
};
use crate::ui::root::{ctrl_scroll, pane_bounds_recorder, zone_recorder};
use crate::ui::views::details_element::DetailsBodyElement;
use crate::ui::views::details_header_element::DetailsHeaderElement;
use atlas_model::file_entry::FileEntry;
use atlas_model::pane::TabId;
use atlas_model::settings::ViewMode;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, MouseButton, SharedString, Window};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{v_flex, ActiveTheme, ElementExt};

/// The table at zoom 1. Header and rows share these, so labels sit over their data.
pub(crate) const DETAILS_ROW_H: f32 = 32.0;
/// The grey band with the columns' names, the gap over it, and the whole header.
pub(crate) const HEADER_BAND_H: f32 = 30.0;
pub(crate) const HEADER_TOP: f32 = 6.0;
pub(crate) const DETAILS_HEADER_H: f32 = 40.0;
/// Space around the band and around a selected row.
pub(crate) const ROW_INSET: f32 = 10.0;
pub(crate) const CHECK_X: f32 = 16.0;
pub(crate) const ICON_X: f32 = 41.0;
pub(crate) const TABLE_ICON: f32 = 20.0;
const NAME_GAP: f32 = 8.0;
pub(crate) const NAME_X: f32 = ICON_X + TABLE_ICON + NAME_GAP;
pub(crate) const NAME_TEXT: f32 = 13.0;
pub(crate) const CELL_TEXT: f32 = 12.0;
/// From a column's edge to its text, in the header and in the rows.
pub(crate) const CELL_PAD: f32 = 11.0;

/// What the columns share: the pane without its right margin.
pub(crate) fn table_width(pane_width: f32, zoom: f32) -> f32 {
    (pane_width - CHECK_X * zoom).max(0.0)
}

impl App {
    /// Render the file view for a pane (Details/Grid/List/Miller). Public to the
    /// crate so `ui::pane_panel::FilePanel` can delegate here.
    pub(crate) fn render_pane(
        &mut self,
        pane_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_view_transition(pane_id, cx);
        if let Some(tab) = self.tab_data_for(pane_id) {
            let mode = if matches!(
                tab.view_mode,
                ViewMode::Details | ViewMode::List | ViewMode::Grid
            ) {
                tab.group_by
            } else {
                atlas_model::tab::GroupBy::None
            };
            let collapsed = tab.collapsed_groups.clone();
            let visibility = (tab.show_files, tab.show_folders);
            let is_branch = tab.is_branch_view;
            if let Some(state) = self.state.tab_states.get_mut(&pane_id) {
                state.is_branch_view = is_branch;
                state.set_visibility(visibility.0, visibility.1);
                state.set_grouping(mode, collapsed);
                state.refresh_miller_visibility();
            }
            self.request_group_times(pane_id);
        }
        self.restore_view_selection(pane_id);
        self.pending_drag_hover_targets.retain(|target| !matches!(target.id,
            crate::ui::drag_hover::DragHoverId::Folder(tab, _) | crate::ui::drag_hover::DragHoverId::Column(tab, _) if tab == pane_id));
        // Keep the last hit-test rects while this pane owns an active rubber drag;
        // cached content may not prepaint immediately after a scoped repaint.
        if !self
            .rubber
            .as_ref()
            .is_some_and(|r| r.target == RubberTarget::Pane(pane_id))
        {
            self.row_rects.borrow_mut().remove(&pane_id);
        }
        let view_mode = self
            .tab_data_for(pane_id)
            .map(|t| t.view_mode.clone())
            .unwrap_or_default();
        self.scroll_handle_for(pane_id);
        let should_scroll_selected = self
            .state
            .tab_states
            .get(&pane_id)
            .is_some_and(|ts| ts.selection.scroll_to_selected);
        if should_scroll_selected && self.scroll_keyboard_selection(pane_id) {
            if let Some(ts) = self.state.tab_states.get_mut(&pane_id) {
                ts.selection.scroll_to_selected = false;
            }
        }
        let mode_name = match &view_mode {
            ViewMode::Grid => "grid",
            ViewMode::List => "list",
            ViewMode::Miller => "miller",
            ViewMode::Tree => "tree",
            ViewMode::Details => "details",
        };
        match &view_mode {
            ViewMode::Grid => crate::perf::count("render.view.grid_dispatch"),
            ViewMode::List => crate::perf::count("render.view.list_dispatch"),
            ViewMode::Miller => crate::perf::count("render.view.miller_dispatch"),
            ViewMode::Tree => crate::perf::count("render.view.tree_dispatch"),
            ViewMode::Details => crate::perf::count("render.view.details"),
        }
        let (entries, visible) = self
            .state
            .tab_states
            .get(&pane_id)
            .map_or((0, 0), |ts| (ts.entries.len(), ts.visible.len()));
        let _perf = crate::perf::span_detail("pane.render", || {
            format!(
                "pane={} mode={mode_name} entries={entries} visible={visible}",
                pane_id.0
            )
        });
        match view_mode {
            ViewMode::Grid => self.render_grid_view_dg(pane_id, window, cx),
            ViewMode::List => self.render_list_view_dg(pane_id, window, cx),
            ViewMode::Miller => self.render_miller_dg(pane_id, window, cx),
            ViewMode::Tree => self.render_tree_view_dg(pane_id, window, cx),
            ViewMode::Details => self.render_details_view(pane_id, window, cx),
        }
    }

    fn render_details_view(
        &mut self,
        pane_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _perf = crate::perf::span("details.render");
        let view = cx.entity();
        let ink = kit::ink(cx);
        let on_accent = cx.theme().accent_foreground;
        let selection = self.selection_colors(pane_id, ink.accent, on_accent, ink.fg, ink.muted);
        let font = window.text_style().font();
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let row_h = DETAILS_ROW_H * zoom;
        let pane_width = self
            .state
            .tab_states
            .get(&pane_id)
            .map(|state| state.last_pane_width)
            .filter(|width| width.is_finite() && *width > 1.0)
            .unwrap_or(800.0);
        let (layout, header_layout) = super::details_dg::presented_layout(
            self,
            pane_id,
            table_width(pane_width, zoom),
            zoom,
            window,
            cx,
        );
        let dragging = self
            .col_dragging
            .filter(|_| self.col_drag_pane == Some(pane_id));

        let files = self.flat_visible_indices(pane_id);
        // Group headings take a row of their own among the files.
        let groups = self.grouped_cells(pane_id, atlas_model::grouping::GroupFlow::Rows);
        let cells = groups
            .as_ref()
            .map_or_else(|| files.clone(), |groups| groups.cells.clone());
        let header = DetailsHeaderElement {
            pane: pane_id,
            app: view.downgrade(),
            layout: header_layout,
            visible: files,
            font: font.clone(),
            zoom,
            sort: self
                .tab_data_for(pane_id)
                .map(|tab| (tab.sort_col, tab.sort_dir))
                .unwrap_or_default(),
            has_type_filter: self
                .type_filters
                .get(&pane_id)
                .is_some_and(|types| !types.is_empty()),
            dragging,
        };

        let inner = if cells.is_empty() {
            div()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    crate::ui::views::on_pane_rubber_mouse_down(&view, pane_id),
                )
                .children(self.empty_state(pane_id, cx))
                .into_any_element()
        } else {
            let scroll = self.scroll_handle_for(pane_id);
            let base_scroll = scroll.0.borrow().base_handle.clone();
            base_scroll.set_line_scroll_height(px(row_h));
            let content_h = cells.len() as f32 * row_h + kit::LIST_BOTTOM * zoom;

            let rename = cells.iter().enumerate().find_map(|(row, &entry)| {
                let input = super::rename::active_input(self, pane_id, entry)?;
                let name = input.read(cx).value();
                Some((row, input, name))
            });
            let rename = rename.map(|(row, input, name)| {
                let height = 22.0 * zoom;
                let font_size = px(NAME_TEXT * zoom);
                // The field's own padding lands its text exactly on the painted name.
                let left = layout.name_x - super::rename::FIELD_PAD * zoom;
                let room = layout.name_col_w + 2.0 * super::rename::FIELD_PAD * zoom;
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(row as f32 * row_h + (row_h - height) * 0.5))
                    .w(px(super::rename::input_width(
                        &name,
                        room,
                        font_size,
                        gpui::FontWeight::NORMAL,
                        window,
                    )))
                    .h(px(height))
                    .child(super::rename::input_element(
                        &input,
                        &view,
                        px(height),
                        font_size,
                        window,
                        cx,
                    ))
            });
            let headings = groups
                .iter()
                .flat_map(|groups| &groups.headers)
                .map(|heading| {
                    crate::ui::group_header::group_header(
                        pane_id,
                        heading,
                        &view,
                        crate::ui::group_header::GroupHeaderColors {
                            fg: ink.fg,
                            muted: ink.muted,
                        },
                        // Its chevron over the checkboxes, its name over the icons.
                        (
                            px(4.0 * zoom),
                            px(heading.cell as f32 * row_h),
                            None,
                            px(row_h),
                        ),
                    )
                });
            let drag_layer = div()
                .id(("details-drag-layer", pane_id.0))
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(content_h))
                .opacity(0.0)
                .on_file_drag_details(view.clone(), pane_id);
            // Beside the table rather than around it: its id changes with the hovered row,
            // which must not reset the state of the rows.
            let tooltip = self
                .details_hover
                .filter(|(pane, _)| *pane == pane_id && self.ctx_menu.is_none())
                .and_then(|(_, entry)| {
                    let file = self.state.tab_states.get(&pane_id)?.entries.get(entry)?;
                    let shows = |column| {
                        let mut columns = layout.columns.iter();
                        columns.any(|shown| shown.column == column && shown.opacity > 0.0)
                    };
                    let told = super::row::Told {
                        name: super::row::name_fits(file, layout.name_col_w, zoom, window),
                        size: shows(DetailsColumn::Size),
                        modified: shows(DetailsColumn::Modified),
                    };
                    super::row::tooltip("details", pane_id, entry, file, told)
                });

            let body = DetailsBodyElement {
                pane: pane_id,
                app: view.downgrade(),
                visible: cells,
                row_h,
                scroll: base_scroll.clone(),
                layout,
                selection,
                focused: pane_id == self.state.focused_tile,
                zoom,
                font,
                dragging,
            };
            let scroll_view = view.clone();
            div()
                .id(("details-viewport", pane_id.0))
                .size_full()
                .relative()
                .overflow_hidden()
                .min_w(px(0.))
                .min_h(px(0.))
                .child(
                    div()
                        .id(("details-scroll", pane_id.0))
                        .size_full()
                        .overflow_y_scroll()
                        .overflow_fade(crate::ui::kit::soft_top(&base_scroll))
                        .track_scroll(&base_scroll)
                        .on_scroll_wheel(move |ev, window, cx| {
                            if ev.modifiers.control || ev.modifiers.platform {
                                ctrl_scroll(ev, pane_id, &scroll_view, window, cx);
                            }
                        })
                        .child(
                            div()
                                .w_full()
                                .h(px(content_h))
                                .relative()
                                .child(body)
                                .child(drag_layer)
                                .children(rename)
                                .children(headings),
                        ),
                )
                .children(tooltip)
                .vertical_scrollbar(&base_scroll)
                .into_any_element()
        };

        let size_view = view.clone();
        crate::ui::views::pane_background_interactions(
            v_flex()
                .id(SharedString::from(format!("pane-{}", pane_id.0)))
                .size_full()
                .overflow_hidden(),
            &view,
            pane_id,
        )
        .child(timed_layout_region(
            "pane.details_header",
            PANE_DETAILS_HEADER_TIMINGS,
            header,
        ))
        .child(timed_layout_region(
            "pane.viewport",
            PANE_VIEWPORT_TIMINGS,
            layout_region(
                "pane.viewport_body",
                self.transition_viewport(pane_id, inner),
            ),
        ))
        .on_prepaint_child(move |bounds: gpui::Bounds<gpui::Pixels>, _window, cx| {
            crate::perf::count("prepaint.details_pane");
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            let changed = size_view
                .read(cx)
                .state
                .tab_states
                .get(&pane_id)
                .is_some_and(|tab| {
                    (tab.last_pane_width - width).abs() > 0.01
                        || (tab.last_pane_height - height).abs() > 1.5
                });
            if changed {
                size_view.update(cx, |app, cx| {
                    if let Some(tab) = app.state.tab_states.get_mut(&pane_id) {
                        tab.last_pane_width = width;
                        tab.last_pane_height = height;
                    }
                    app.notify_pane(pane_id, cx);
                });
            }
        })
        .when(cfg!(windows), |el| {
            el.on_prepaint_child(zone_recorder(pane_id, &view))
        })
        .on_prepaint_child(pane_bounds_recorder(pane_id, &view))
        .into_any_element()
    }
}

/// Semantic category label for the Type column and filter overlay.
pub fn entry_type_label(entry: &FileEntry) -> String {
    let key = atlas_model::file_entry::file_category(&entry.kind(), entry.extension().as_deref());
    rust_i18n::t!(key).into_owned()
}

pub(crate) fn entry_display_size(entry: &FileEntry) -> String {
    entry
        .size()
        .map(crate::ui::humanize::format_size)
        .unwrap_or_default()
}

pub(crate) fn entry_display_date(entry: &FileEntry) -> String {
    entry
        .modified
        .map(crate::ui::humanize::format_date)
        .unwrap_or_default()
}

impl App {
    /// Live drag-reorder: place `dragged` at the slot the cursor is over (`local_x`
    /// is header-relative). Every position is reachable, including the last.
    /// Hysteresis prevents rapid jitter around midpoints. On a real change we snapshot
    /// the destination order. Presentation springs retain their own positions and
    /// velocities; their moving slots never influence the insertion decision.
    pub(crate) fn reorder_details_live(
        &mut self,
        pane_id: TabId,
        dragged: DetailsColumn,
        local_x: f32,
        zoom_scale: f32,
    ) {
        self.col_dragging = Some(dragged);
        self.col_drag_x = local_x;
        let mut prefs = self.details_prefs_for(pane_id);
        let old = prefs.order;

        // Insertion index: check against each column's midpoint with hysteresis
        let pane_width = self
            .state
            .tab_states
            .get(&pane_id)
            .map_or(800.0, |ts| ts.last_pane_width);
        let available = table_width(pane_width, zoom_scale);
        let target = crate::ui::views::details_dg::responsive_layout(
            available,
            zoom_scale,
            prefs.widths,
            &old,
        );
        let dragged_idx = old.iter().position(|c| *c == dragged).unwrap_or(0);
        let mut destination = dragged_idx;
        let hysteresis = 14.0 * zoom_scale;

        for (i, column) in old.iter().enumerate() {
            let Some(slot) = target.columns.iter().find(|c| c.column == *column) else {
                continue;
            };
            let x = slot.x;
            let w = slot.w;
            if *column != dragged {
                let threshold = if dragged_idx < i {
                    x + w * 0.5 + hysteresis
                } else {
                    x + w * 0.5 - hysteresis
                };
                if dragged_idx < i && local_x > threshold {
                    destination = destination.max(i);
                } else if dragged_idx > i && local_x < threshold {
                    destination = destination.min(i);
                }
            }
        }

        let mut order: Vec<DetailsColumn> = old.iter().copied().filter(|c| *c != dragged).collect();
        order.insert(destination.min(order.len()), dragged);
        if let Ok(order) = <[DetailsColumn; 3]>::try_from(order) {
            if order != old {
                prefs.order = order;
                self.set_details_prefs(pane_id, prefs);
            }
        }
    }

    /// End a drag-reorder: drop the floating state and persist the final order.
    pub(crate) fn finish_details_reorder(&mut self) {
        let pane = self.col_drag_pane.unwrap_or(self.state.focused_tile);
        self.col_drag_pane = None;
        if self.col_dragging.take().is_some() {
            self.persist_details_columns(pane);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DetailsColumnLayout {
    pub column: DetailsColumn,
    /// From the pane's left edge.
    pub x: f32,
    pub w: f32,
    /// A column too narrow to be read fades away before it closes.
    pub opacity: f32,
}

#[derive(Clone)]
pub(crate) struct DetailsRowLayout {
    pub name_x: f32,
    /// Room for the name itself.
    pub name_col_w: f32,
    /// Where the name column ends and the first of the others begins.
    pub name_right: f32,
    /// The others, from left to right.
    pub columns: Vec<DetailsColumnLayout>,
}

pub(crate) fn prime_details_file_icons_range(
    app: &mut App,
    pane_id: TabId,
    visible: &[usize],
    start: usize,
    end: usize,
) {
    let files = {
        let Some(ts) = app.state.tab_states.get(&pane_id) else {
            return;
        };
        // Prime a viewport's worth of rows beyond both edges: type icons resolve off
        // thread, so they must be requested before their rows scroll into view.
        let span = end.saturating_sub(start).max(8);
        let start = start.saturating_sub(span);
        let end = end.saturating_add(span).min(visible.len());
        (start..end)
            .filter_map(|i| {
                let entry = ts.entries.get(*visible.get(i)?)?;
                Some(crate::ui::file_icons::FileIconRef {
                    path: entry.path(),
                    kind: entry.kind().clone(),
                    extension: entry
                        .extension()
                        .as_ref()
                        .map(|s| gpui::SharedString::from(s.to_string())),
                })
            })
            .collect::<Vec<_>>()
    };
    for file in &files {
        app.maybe_request_file_icon(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::DetailsHitModel;
    use gpui::{point, size};
    use std::sync::Arc;

    fn hit_model() -> DetailsHitModel {
        DetailsHitModel {
            presented_rows: Vec::new(),
            name_right: None,
            bounds: gpui::Bounds {
                origin: point(px(10.0), px(100.0)),
                size: size(px(300.0), px(96.0)),
            },
            scroll_y: 48.0,
            row_h: 24.0,
            visible: Arc::new(vec![3, 5, 8, 13, 21, 34, 55]),
            start_idx: 2,
            end_idx: 6,
            total_count: 7,
        }
    }

    #[test]
    fn details_hit_row_from_window_point_with_scroll() {
        let model = hit_model();
        let pos = point(px(24.0), px(101.0));

        assert_eq!(model.hit_visible_pos(pos), Some(2));
        assert_eq!(model.hit_entry(pos), Some(8));
    }

    #[test]
    fn details_hit_background_returns_none() {
        let model = hit_model();

        assert_eq!(model.hit_entry(point(px(9.0), px(120.0))), None);
        assert_eq!(model.hit_entry(point(px(24.0), px(197.0))), None);
    }

    #[test]
    fn details_hit_clips_to_visible_range() {
        let mut model = hit_model();

        assert_eq!(model.hit_entry(point(px(24.0), px(125.0))), Some(13));
        model.end_idx = 5;
        assert_eq!(model.hit_entry(point(px(24.0), px(195.0))), None);
    }

    #[test]
    fn details_row_bounds_are_window_space() {
        let model = hit_model();
        let bounds = model.row_bounds(3);

        assert_eq!(bounds.origin.x, px(10.0));
        assert_eq!(bounds.origin.y, px(124.0));
        assert_eq!(bounds.size.height, px(24.0));
    }

    #[test]
    fn details_content_offset_hits_entry_for_drag_layer() {
        let model = hit_model();

        assert_eq!(
            model.hit_entry_at_content_offset(point(px(30.0), px(0.0))),
            Some(3)
        );
        assert_eq!(
            model.hit_entry_at_content_offset(point(px(30.0), px(72.0))),
            Some(13)
        );
        assert_eq!(
            model.hit_entry_at_content_offset(point(px(30.0), px(200.0))),
            None
        );
    }

    #[test]
    fn sorting_hits_the_presented_file_including_drag_and_folder_bounds() {
        let mut model = hit_model();
        model.presented_rows = vec![(2, 72.0), (3, 48.0), (4, 96.0), (5, 120.0)];
        assert_eq!(model.hit_entry(point(px(24.0), px(101.0))), Some(13));
        assert_eq!(
            model.hit_entry_at_content_offset(point(px(24.0), px(49.0))),
            Some(13)
        );
        assert_eq!(model.row_bounds(3).origin.y, px(100.0));
        // The last painted row owns overlap, matching GPU painter order.
        model.presented_rows = vec![(2, 48.0), (3, 50.0)];
        assert_eq!(model.hit_entry(point(px(24.0), px(105.0))), Some(13));
    }
}
