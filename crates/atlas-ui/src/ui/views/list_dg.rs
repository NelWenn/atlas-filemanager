//! List view: names flow down a column, then into the next one, and the view scrolls sideways.
//!
//! Cells are placed by arithmetic, only those on screen are built, and `GridHitModel` answers
//! every pointer question with the cells that were really painted.

use super::row::{self, FileRow, RowInk};
use crate::app::{App, GridHitModel};
use crate::ui::dg::motion::{presentation_epoch, CellMotion, PresenceMotion};
use crate::ui::dg::scroll::{apply_deferred, live_span};
use crate::ui::drag::FileDragSource as _;
use crate::ui::group_header::{group_header, GroupHeaderColors};
use crate::ui::kit;
use crate::ui::root::ctrl_scroll;
use crate::ui::views::details::ROW_INSET;
use atlas_model::grouping::GroupFlow;
use atlas_model::pane::TabId;
use gpui::prelude::*;
use gpui::{
    div, point, px, size, AbsoluteLength, AnyElement, App as GpuiApp, Bounds, Context,
    DispatchPhase, Edges, Font, Hitbox, HitboxBehavior, Hsla, MouseButton, MouseDownEvent, Pixels,
    WeakEntity, Window,
};
use gpui_component::scroll::ScrollableElement;
use gpui_component::ActiveTheme;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// The list at zoom 1.
const COL_W: f32 = 240.0;
const COL_GAP: f32 = 10.0;
const ROW_H: f32 = 28.0;
/// Air over the first row.
const TOP: f32 = 6.0;
/// From the edge of a cell to its icon: files line up with the pane's title.
const PAD: f32 = 6.0;
const NAME_END: f32 = 8.0;
/// Over this distance, columns that go on past an edge fade away.
const EDGE_FADE: f32 = 18.0;

/// Where cells go, in the scrolled content.
#[derive(Clone, Copy)]
struct ListLayout {
    zoom: f32,
    /// Air on both sides of the columns.
    pad: f32,
    rows: usize,
    cell_w: f32,
    row_h: f32,
    /// From one column to the next.
    stride: f32,
}

impl ListLayout {
    fn new(width: f32, height: f32, zoom: f32) -> Self {
        let (pad, row_h) = (ROW_INSET * zoom, ROW_H * zoom);
        let cell_w = (COL_W * zoom).min(width - 2.0 * pad).max(1.0);
        Self {
            zoom,
            pad,
            rows: (((height - kit::LIST_BOTTOM * zoom) / row_h).floor() as usize).max(1),
            cell_w,
            row_h,
            stride: cell_w + COL_GAP * zoom,
        }
    }

    fn origin(&self, cell: usize) -> (f32, f32) {
        (
            self.pad + (cell / self.rows) as f32 * self.stride,
            (cell % self.rows) as f32 * self.row_h,
        )
    }

    fn width(&self, cells: usize) -> f32 {
        let columns = cells.div_ceil(self.rows) as f32;
        2.0 * self.pad + columns * self.stride - COL_GAP * self.zoom
    }

    fn cell(&self, x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(self.cell_w), px(self.row_h)))
    }

    /// Where the icon starts and the name stops.
    fn label(&self, cell: Bounds<Pixels>) -> (Pixels, Pixels) {
        (
            cell.left() + px(PAD * self.zoom),
            cell.right() - px(NAME_END * self.zoom),
        )
    }
}

struct ListCanvas {
    pane: TabId,
    app: WeakEntity<App>,
    /// Entry of each cell; group headings hold a virtual cell.
    cells: Arc<Vec<usize>>,
    scroll: gpui::ScrollHandle,
    layout: ListLayout,
    selection: (Hsla, Hsla),
    font: Font,
}

#[derive(Clone)]
struct ListCell {
    cell: usize,
    entry: usize,
    /// Place in the scrolled content, motion included.
    x: f32,
    y: f32,
    file: FileRow,
}

impl ListCanvas {
    /// Cells on screen at their resting place, read from the app's state.
    fn collect(&self, span: Range<usize>, app: &App) -> Vec<ListCell> {
        let Some(tab) = app.state.tab_states.get(&self.pane) else {
            return Vec::new();
        };
        let selected = |cell: usize| {
            self.cells
                .get(cell)
                .is_some_and(|entry| tab.selection.selected.contains(entry))
        };
        span.filter_map(|cell| {
            let entry = *self.cells.get(cell)?;
            let (x, y) = self.layout.origin(cell);
            let row = cell % self.layout.rows;
            Some(ListCell {
                cell,
                entry,
                x,
                y,
                file: FileRow {
                    selected: selected(cell),
                    cursor: tab.selection.keyboard_cursor == Some(entry),
                    hovered: app.list_hover == Some((self.pane, entry)),
                    joins: (
                        row > 0 && selected(cell - 1),
                        row + 1 < self.layout.rows && selected(cell + 1),
                    ),
                    ..FileRow::new(tab.entries.get(entry)?, self.pane, app)
                },
            })
        })
        .collect()
    }

    fn prepaint(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> Option<(Hitbox, Vec<ListCell>)> {
        let _perf = crate::perf::span("list_dg.prepaint");
        crate::perf::count("list_dg.prepaint");
        let app_entity = self.app.upgrade()?;
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let (pane, layout) = (self.pane, self.layout);
        // Smooth scrolling moves on after render: only the offset of this very pass
        // tells which columns are on screen.
        let viewport = self.scroll.bounds();
        let scroll_x = (-f32::from(self.scroll.offset().x)).max(0.0);
        let width = f32::from(viewport.size.width);
        let columns = self.cells.len().div_ceil(layout.rows);
        let from = scroll_x - layout.pad;
        let (first, last) = live_span(from, from + width, layout.stride, 1, columns);
        let span = first * layout.rows..(last * layout.rows).min(self.cells.len());

        let now = Instant::now();
        let (mut cells, epoch, instant) = {
            let app = app_entity.read(cx);
            let (epoch, instant) = row::settle(app, pane, cx);
            (self.collect(span.clone(), app), epoch, instant)
        };
        let epoch = presentation_epoch(
            epoch,
            &[
                f32::from(bounds.size.height),
                layout.cell_w,
                layout.row_h,
                layout.rows as f32,
            ],
        );
        let motion = window.use_keyed_state(("list-motion", pane.0), cx, |_, _| {
            CellMotion::<PathBuf>::new(epoch, [0.0; 3])
        });
        let targets: Vec<_> = cells
            .iter()
            .map(|cell| (cell.file.path.clone(), cell.cell, cell.x, cell.y))
            .collect();
        let view = [scroll_x, layout.row_h, width];
        let (places, moving) = motion.update(cx, |motion, _| {
            motion.sample(&targets, epoch, view, instant, now)
        });
        if moving {
            for (cell, (_, x, y)) in cells.iter_mut().zip(places) {
                (cell.x, cell.y) = (x, y);
                cell.file.joins = (false, false);
            }
        }

        let model = GridHitModel {
            presented: if moving {
                let origin = viewport.origin - point(px(scroll_x), px(0.0));
                cells
                    .iter()
                    .map(|cell| (cell.cell, layout.cell(cell.x, cell.y) + origin))
                    .collect()
            } else {
                Vec::new()
            },
            bounds: viewport,
            pad_x: layout.pad,
            pad_y: 0.0,
            scroll_x,
            scroll_y: 0.0,
            cell_w: layout.cell_w,
            cell_h: layout.row_h,
            cols: columns,
            major_rows: layout.rows,
            pitch_y: layout.row_h,
            pitch_x: layout.stride,
            visible: self.cells.clone(),
            start_idx: span.start,
            end_idx: span.end,
            total_count: self.cells.len(),
            bands: Default::default(),
        };
        let on_screen = viewport.intersect(&window.content_mask().bounds);
        let has_drag = cx.has_active_drag();
        app_entity.update(cx, |app, cx| {
            let rects: Vec<_> = cells
                .iter()
                .map(|cell| (cell.entry, model.cell_bounds(cell.cell)))
                .collect();
            let folders = cells
                .iter()
                .zip(&rects)
                .filter(|(cell, _)| cell.file.folder);
            let folders = folders
                .map(|(cell, (_, rect))| (cell.file.path.clone(), rect.intersect(&on_screen)));
            row::register_folders(app, pane, has_drag, folders);
            app.row_rects.borrow_mut().insert(pane, rects);
            app.list_hit.insert(pane, model);
            app.refresh_rubber_for_pane(pane, cx);
            super::details::prime_details_file_icons_range(
                app,
                pane,
                &self.cells,
                span.start,
                span.end,
            );
        });

        let presence = window.use_keyed_state(("list-presence", pane.0), cx, |_, _| {
            PresenceMotion::<PathBuf, ListCell>::new()
        });
        let epoch = presentation_epoch(epoch, &[scroll_x, width]);
        let (samples, fading) = presence.update(cx, |presence, _| {
            let cells = cells.into_iter().map(|cell| (cell.file.path.clone(), cell));
            presence.sample(cells.collect(), epoch, instant, now)
        });
        if moving || fading {
            window.request_animation_frame();
        }
        let cells = samples
            .into_iter()
            .map(|sample| {
                let mut cell = sample.value;
                cell.file.present(sample.opacity, sample.interactive);
                cell
            })
            .collect();
        Some((hitbox, cells))
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        cells: &[ListCell],
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let _perf = crate::perf::span("list_dg.paint");
        crate::perf::count("list_dg.paint");
        let with = RowInk {
            app: &self.app,
            ink: kit::ink(cx),
            font: &self.font,
            selection: self.selection,
            zoom: self.layout.zoom,
        };
        for cell in cells {
            let pill = self.layout.cell(cell.x, cell.y) + bounds.origin;
            let label = self.layout.label(pill);
            cell.file
                .paint(&with, pill, label, window, cx, |_, _, _| {});
        }
    }

    /// One set of listeners for the whole list.
    fn listen(&self, hitbox: Hitbox, window: &mut Window, cx: &mut GpuiApp) {
        let pane = self.pane;
        row::follow_pointer(
            self.app.clone(),
            pane,
            hitbox.clone(),
            hitbox.origin,
            |app| &mut app.list_hover,
            move |app, at| app.list_hit.get(&pane)?.hit_entry(at),
            window,
            cx,
        );
        let app = self.app.clone();
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let handled = app.update(cx, |app, cx| {
                let model = app.list_hit.get(&pane);
                let Some(model) = model.filter(|model| model.bounds.contains(&ev.position)) else {
                    return false;
                };
                let hit = model.hit_entry(ev.position);
                match ev.button {
                    MouseButton::Left => app.details_left_mouse_down(
                        pane,
                        hit,
                        ev.position,
                        ev.modifiers.shift,
                        ev.modifiers.control || ev.modifiers.platform,
                        ev.click_count,
                        cx,
                    ),
                    MouseButton::Right => {
                        app.details_right_mouse_down(pane, hit, ev.position, window, cx);
                    }
                    _ => return false,
                }
                true
            });
            if handled.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
    }
}

impl App {
    pub(crate) fn render_list_view_dg(
        &mut self,
        pane: TabId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::perf::count("render.view.list_dg");
        self.view_frame(pane, Self::list_body, cx)
    }

    fn list_body(
        &mut self,
        pane: TabId,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height) - TOP * zoom;
        let layout = ListLayout::new(width, height, zoom);
        // Group headings take a cell of their own among the files.
        let groups = self.grouped_cells(pane, GroupFlow::Columns { rows: layout.rows });
        let cells = groups.as_ref().map_or_else(
            || self.flat_visible_indices(pane),
            |groups| groups.cells.clone(),
        );
        if cells.is_empty() {
            self.list_hit.remove(&pane);
            return div()
                .size_full()
                .children(self.empty_state(pane, cx))
                .into_any_element();
        }

        let view = cx.entity();
        let ink = kit::ink(cx);
        let content_w = layout.width(cells.len());
        let max = (content_w - width).max(0.0);
        let scroll = self.scroll_handle_for(pane);
        let base = scroll.0.borrow().base_handle.clone();
        base.set_bottom_scroll_margin(0.0);
        // One notch of the wheel turns one column.
        let (_, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        base.set_line_scroll_height(px(layout.stride / 3.0 / boost.max(1.0)));
        apply_deferred(&scroll, false, width, max, |cell| {
            let left = layout.origin(cell).0 - layout.pad;
            (cell < cells.len()).then_some((left, layout.cell_w + 2.0 * layout.pad))
        });
        let scroll_x = (-f32::from(base.offset().x)).min(max).max(0.0);

        let rename = self.renaming(pane).and_then(|(path, input)| {
            let entries = &self.state.tab_states.get(&pane)?.entries;
            let cell = cells
                .iter()
                .position(|entry| entries.get(*entry).is_some_and(|file| file.is_at(&path)))?;
            let (x, y) = layout.origin(cell);
            let cell = layout.cell(x, y);
            let (icon_x, right) = layout.label(cell);
            let name = row::name_bounds(cell, icon_x, right, zoom);
            Some(row::rename_field(&input, &view, name, zoom, window, cx))
        });
        let headings = groups
            .iter()
            .flat_map(|groups| &groups.headers)
            .map(|heading| {
                let (x, y) = layout.origin(heading.cell);
                let width = layout.stride - (COL_GAP - PAD) * zoom;
                group_header(
                    pane,
                    heading,
                    &view,
                    GroupHeaderColors {
                        fg: ink.fg,
                        muted: ink.muted,
                    },
                    (px(x - PAD * zoom), px(y), Some(px(width)), px(layout.row_h)),
                )
            });
        let tooltip = self
            .list_hover
            .filter(|(owner, _)| *owner == pane && self.ctx_menu.is_none())
            .and_then(|(_, entry)| {
                let file = self.state.tab_states.get(&pane)?.entries.get(entry)?;
                row::tooltip("list", pane, entry, file, row::Told::default())
            });

        let list = ListCanvas {
            pane,
            app: view.downgrade(),
            cells,
            scroll: base.clone(),
            layout,
            selection: self.selection_colors(
                pane,
                ink.accent,
                cx.theme().accent_foreground,
                ink.fg,
                ink.muted,
            ),
            font: window.text_style().font(),
        };
        let canvas = gpui::canvas(
            move |bounds, window, cx| (list.prepaint(bounds, window, cx), list),
            |bounds, (painted, list), window, cx| {
                if let Some((hitbox, cells)) = painted {
                    list.paint(bounds, &cells, window, cx);
                    list.listen(hitbox, window, cx);
                }
            },
        );
        let drag_layer = div()
            .id(("list-drag-layer", pane.0))
            .absolute()
            .size_full()
            .opacity(0.0)
            .on_file_drag_list(view.clone(), pane);
        let fade = EDGE_FADE * zoom;
        let wheel_view = view.clone();
        div()
            .relative()
            .size_full()
            .pt(px(TOP * zoom))
            .child(
                div()
                    .id(("list-scroll", pane.0))
                    .size_full()
                    .overflow_x_scroll()
                    .overflow_fade(Edges {
                        left: px(scroll_x.min(fade)).into(),
                        right: px((max - scroll_x).min(fade)).into(),
                        ..Edges::<AbsoluteLength>::zero()
                    })
                    .track_scroll(&base)
                    .on_scroll_wheel(move |ev, window, cx| {
                        ctrl_scroll(ev, pane, &wheel_view, window, cx);
                    })
                    .child(
                        div()
                            .w(px(content_w))
                            .min_w_full()
                            .h_full()
                            .relative()
                            .child(canvas.absolute().size_full())
                            .child(drag_layer)
                            .children(rename)
                            .children(headings),
                    ),
            )
            .children(tooltip)
            .horizontal_scrollbar(&base)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_flow_down_then_right() {
        let layout = ListLayout::new(900.0, 300.0, 1.0);
        assert_eq!(layout.rows, 10);
        assert_eq!(layout.origin(9), (10.0, 252.0));
        assert_eq!(layout.origin(10), (260.0, 0.0));
        assert_eq!(layout.width(25), 760.0);
        // A pane narrower than a column, then one too short for a row.
        assert_eq!(ListLayout::new(180.0, 300.0, 1.0).cell_w, 160.0);
        assert_eq!(ListLayout::new(900.0, 4.0, 1.0).rows, 1);
    }

    #[test]
    fn a_press_finds_the_painted_cell_and_misses_the_gaps() {
        let model = GridHitModel {
            presented: Vec::new(),
            bounds: Bounds::new(point(px(0.0), px(20.0)), size(px(520.0), px(84.0))),
            pad_x: 10.0,
            pad_y: 0.0,
            scroll_x: 250.0,
            scroll_y: 0.0,
            cell_w: 240.0,
            cell_h: 28.0,
            cols: 3,
            major_rows: 3,
            pitch_y: 28.0,
            pitch_x: 250.0,
            visible: Arc::new((100..108).collect()),
            start_idx: 0,
            end_idx: 8,
            total_count: 8,
            bands: Default::default(),
        };
        // Scrolled by one column: the left edge shows cells 3 to 5.
        let hit = |x: f32, y: f32| model.hit_entry(point(px(x), px(y)));
        assert_eq!(hit(15.0, 25.0), Some(103));
        assert_eq!(hit(15.0, 53.0), Some(104));
        // Between two columns, then past the last file.
        assert_eq!(hit(253.0, 25.0), None);
        assert_eq!(hit(265.0, 81.0), None);
        assert_eq!(model.slot(7), (1, 2));
        for cell in 3..8 {
            let center = model.cell_bounds(cell).center();
            assert_eq!(model.hit_visible_pos(center), Some(cell));
        }
    }
}
