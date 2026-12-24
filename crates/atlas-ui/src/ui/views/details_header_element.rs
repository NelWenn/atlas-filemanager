//! Header of the Details view: a quiet band with the columns' names.
//!
//! One element paints labels, sort chevron and resize grips, and handles sorting,
//! reordering and the start of a resize. `interactions.rs` follows a resize to its end.

use crate::app::{App, ColResizeState, DetailsColumn};
use crate::input::action::Action;
use crate::ui::icons::AtlasIcon;
use crate::ui::kit;
use crate::ui::selection_checkbox::{self, CheckState};
use crate::ui::surface::{
    hit_first, line_width, paint_rounded, paint_svg_icon, paint_svg_turned, shape_text_truncated,
    Slot,
};
use crate::ui::views::details::{
    DetailsRowLayout, CELL_PAD, CELL_TEXT, CHECK_X, DETAILS_HEADER_H, HEADER_BAND_H, HEADER_TOP,
    ICON_X, ROW_INSET,
};
use atlas_model::file_entry::{SortColumn, SortDir};
use atlas_model::pane::TabId;
use gpui::ColorExt as _;
use gpui::{
    point, px, size, App as GpuiApp, Bounds, CursorStyle, DispatchPhase, Element, ElementId, Font,
    FontWeight, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement,
    KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    ShapedLine, SharedString, Style, TextAlign, WeakEntity, Window,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const RESIZE_HALF: f32 = 6.0;
const CHEVRON: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderHit {
    SelectAll,
    FilterType,
    ResizeName,
    ResizeMeta(DetailsColumn),
    SortName,
    SortMeta(DetailsColumn),
}

struct HeaderPress {
    hit: HeaderHit,
    start_screen_x: f32,
    moved: bool,
    start_order: [DetailsColumn; 3],
    grab_x: f32,
}

pub(crate) struct DetailsHeaderElement {
    pub pane: TabId,
    pub app: WeakEntity<App>,
    pub layout: DetailsRowLayout,
    /// Files the checkbox selects.
    pub visible: Arc<Vec<usize>>,
    pub font: Font,
    pub zoom: f32,
    pub sort: (SortColumn, SortDir),
    pub has_type_filter: bool,
    pub dragging: Option<DetailsColumn>,
}

struct Label {
    /// `None` for the name.
    column: Option<DetailsColumn>,
    /// The column itself, then where its text starts.
    slot: Slot,
    text_x: f32,
    line: ShapedLine,
    active: bool,
}

pub(crate) struct DetailsHeaderPrepaint {
    hitbox: Hitbox,
    labels: Vec<Label>,
    targets: Vec<(Slot, HeaderHit)>,
    grips: Vec<Hitbox>,
    check_state: CheckState,
    /// 0 with the largest first, 1 with the smallest first.
    turn: f32,
}

impl IntoElement for DetailsHeaderElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

/// The part of the header that shows and reacts.
fn below_gap(mut bounds: Bounds<Pixels>, zoom: f32) -> Bounds<Pixels> {
    let gap = px(HEADER_TOP * zoom);
    bounds.origin.y += gap;
    bounds.size.height -= gap;
    bounds
}

fn column_label(column: DetailsColumn) -> String {
    match column {
        DetailsColumn::Size => rust_i18n::t!("column_size").into_owned(),
        DetailsColumn::Modified => rust_i18n::t!("column_modified").into_owned(),
        DetailsColumn::Type => rust_i18n::t!("column_type").into_owned(),
    }
}

fn sort_for_column(column: DetailsColumn) -> SortColumn {
    match column {
        DetailsColumn::Size => SortColumn::Size,
        DetailsColumn::Modified => SortColumn::Modified,
        DetailsColumn::Type => SortColumn::Extension,
    }
}

fn header_targets(
    layout: &DetailsRowLayout,
    width: f32,
    height: f32,
    zoom: f32,
) -> Vec<(Slot, HeaderHit)> {
    let mut targets = Vec::new();
    if layout.name_right >= ICON_X * zoom {
        targets.push((
            Slot::new(
                ROW_INSET * zoom,
                0.0,
                (ICON_X - ROW_INSET - 4.0) * zoom,
                height,
            ),
            HeaderHit::SelectAll,
        ));
    }
    if !layout.columns.is_empty() {
        targets.push((
            Slot::new(
                layout.name_right - RESIZE_HALF * zoom,
                0.0,
                2.0 * RESIZE_HALF * zoom,
                height,
            ),
            HeaderHit::ResizeName,
        ));
    }
    // The trailing edge only mirrors the previous divider, so it gets no grip.
    let last = layout.columns.len().saturating_sub(1);
    for (i, col) in layout.columns.iter().enumerate() {
        let edge = col.x + col.w;
        if i != last && col.w >= 16.0 * zoom {
            targets.push((
                Slot::new(
                    edge - RESIZE_HALF * zoom,
                    0.0,
                    2.0 * RESIZE_HALF * zoom,
                    height,
                ),
                HeaderHit::ResizeMeta(col.column),
            ));
        }
    }
    for col in &layout.columns {
        if col.column == DetailsColumn::Type && col.w >= 52.0 * zoom {
            targets.push((
                Slot::new(col.x + col.w - 30.0 * zoom, 0.0, 22.0 * zoom, height),
                HeaderHit::FilterType,
            ));
        }
    }
    targets.push((
        Slot::new(
            ICON_X * zoom,
            0.0,
            (layout.name_right - ICON_X * zoom).max(0.0),
            height,
        ),
        HeaderHit::SortName,
    ));
    for col in &layout.columns {
        targets.push((
            Slot::new(col.x, 0.0, col.w, height),
            HeaderHit::SortMeta(col.column),
        ));
    }
    for (slot, _) in &mut targets {
        slot.x = slot.x.max(0.0);
        slot.w = slot.w.min((width - slot.x).max(0.0));
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_and_resize_grips_win_over_sorting_at_every_zoom() {
        for zoom in [0.75, 1.0, 1.5, 2.0] {
            let layout = DetailsRowLayout {
                name_x: 69.0 * zoom,
                name_col_w: 155.0 * zoom,
                name_right: 200.0 * zoom,
                columns: vec![crate::ui::views::details::DetailsColumnLayout {
                    column: DetailsColumn::Type,
                    x: 200.0 * zoom,
                    w: 120.0 * zoom,
                    opacity: 1.0,
                }],
            };
            let targets = header_targets(&layout, 340.0 * zoom, DETAILS_HEADER_H * zoom, zoom);
            assert_eq!(
                hit_first(&targets, 24.0 * zoom, 12.0 * zoom),
                Some(HeaderHit::SelectAll)
            );
            assert_eq!(
                hit_first(&targets, 200.0 * zoom, 12.0 * zoom),
                Some(HeaderHit::ResizeName)
            );
            assert_eq!(
                hit_first(&targets, 318.0 * zoom, 12.0 * zoom),
                Some(HeaderHit::SortMeta(DetailsColumn::Type))
            );
            assert_eq!(
                hit_first(&targets, 300.0 * zoom, 12.0 * zoom),
                Some(HeaderHit::FilterType)
            );
            assert_eq!(
                hit_first(&targets, 245.0 * zoom, 12.0 * zoom),
                Some(HeaderHit::SortMeta(DetailsColumn::Type))
            );
            assert_eq!(
                hit_first(&targets, 300.0 * zoom, (DETAILS_HEADER_H + 1.0) * zoom),
                None
            );
        }
    }
}

impl Element for DetailsHeaderElement {
    type RequestLayoutState = ();
    type PrepaintState = DetailsHeaderPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(SharedString::from(format!(
            "details-header-{}",
            self.pane.0
        ))))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> (LayoutId, ()) {
        crate::perf::count("details.header.layout");
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(DETAILS_HEADER_H * self.zoom).into();
        style.flex_shrink = 0.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> DetailsHeaderPrepaint {
        crate::perf::count("details.header.prepaint");
        let z = self.zoom;
        let bounds = below_gap(bounds, z);
        // Occluding popovers and dialogs silence the header through this hitbox.
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let targets = header_targets(
            &self.layout,
            f32::from(bounds.size.width),
            HEADER_BAND_H * z,
            z,
        );
        let grips = targets
            .iter()
            .filter(|(_, hit)| matches!(hit, HeaderHit::ResizeName | HeaderHit::ResizeMeta(_)))
            .map(|(slot, _)| {
                window.insert_hitbox(slot.to_bounds(bounds.origin), HitboxBehavior::Normal)
            })
            .collect();
        let check_state = self
            .app
            .upgrade()
            .and_then(|app| {
                let app = app.read(cx);
                let selection = &app.state.tab_states.get(&self.pane)?.selection;
                // Only visible files are ever selected: counting them is enough.
                Some(match selection.selected.len() {
                    0 => CheckState::Empty,
                    count if count == self.visible.len() => CheckState::Checked,
                    _ => CheckState::Mixed,
                })
            })
            .unwrap_or(CheckState::Empty);

        let ink = kit::ink(cx);
        let mut font = self.font.clone();
        font.weight = FontWeight::MEDIUM;
        let name = Slot::new(ICON_X * z, 0.0, self.layout.name_right - ICON_X * z, 0.0);
        let columns = self.layout.columns.iter().map(|column| {
            (
                Some(column.column),
                Slot::new(column.x, 0.0, column.w, 0.0),
                column.x + CELL_PAD * z,
                column.opacity,
            )
        });
        let labels = std::iter::once((None, name, name.x, 1.0))
            .chain(columns)
            .filter(|(.., opacity)| *opacity > 0.0)
            .map(|(column, slot, text_x, opacity)| {
                let active = self.sort.0 == column.map_or(SortColumn::Name, sort_for_column);
                let text =
                    column.map_or_else(|| rust_i18n::t!("column_name").into_owned(), column_label);
                let chevron = if active { (CHEVRON + 6.0) * z } else { 0.0 };
                let room = slot.x + slot.w - text_x - chevron - 4.0 * z;
                let color = if active { ink.fg } else { ink.muted }.opacity(opacity);
                let line = shape_text_truncated(
                    &text,
                    &font,
                    px(CELL_TEXT * z),
                    color,
                    room.max(0.0),
                    window,
                );
                // Over the sizes, which end together.
                let text_x = if column == Some(DetailsColumn::Size) {
                    slot.x + slot.w - CELL_PAD * z - chevron - line_width(&line)
                } else {
                    text_x
                };
                Label {
                    column,
                    slot,
                    text_x,
                    line,
                    active,
                }
            })
            .collect();
        let instant = cx.reduce_motion();
        let turn = kit::glide(
            SharedString::from(format!("details-sort-turn-{}", self.pane.0)),
            if self.sort.1 == SortDir::Asc {
                1.0
            } else {
                0.0
            },
            kit::GLIDE,
            instant,
            window,
            cx,
        );
        DetailsHeaderPrepaint {
            hitbox,
            labels,
            targets,
            grips,
            check_state,
            turn,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        prepaint: &mut DetailsHeaderPrepaint,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        crate::perf::count("details.header.paint");
        let bounds = below_gap(bounds, self.zoom);
        self.paint_band(bounds, prepaint, window, cx);
        self.listen(bounds, prepaint, window, cx);
    }
}

impl DetailsHeaderElement {
    fn paint_band(
        &self,
        bounds: Bounds<Pixels>,
        prepaint: &DetailsHeaderPrepaint,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let z = self.zoom;
        let ink = kit::ink(cx);
        let mouse = window.mouse_position() - bounds.origin;
        let hover = prepaint
            .hitbox
            .is_hovered(window)
            .then(|| hit_first(&prepaint.targets, mouse.x.into(), mouse.y.into()))
            .flatten();
        for grip in &prepaint.grips {
            window.set_cursor_style(CursorStyle::ResizeColumn, grip);
        }

        let band = Slot::new(
            ROW_INSET * z,
            0.0,
            f32::from(bounds.size.width) - 2.0 * ROW_INSET * z,
            HEADER_BAND_H * z,
        );
        paint_rounded(window, band.to_bounds(bounds.origin), 8.0 * z, ink.fill);
        let middle = band.h * 0.5;

        if prepaint
            .targets
            .iter()
            .any(|(_, hit)| *hit == HeaderHit::SelectAll)
        {
            let edge = selection_checkbox::ROW_SIZE * z;
            selection_checkbox::paint(
                window,
                cx,
                bounds.origin + point(px(CHECK_X * z + edge * 0.5), px(middle)),
                edge,
                prepaint.check_state,
                false,
                None,
            );
        }

        let filter = prepaint
            .targets
            .iter()
            .find(|(_, hit)| *hit == HeaderHit::FilterType)
            .map(|(slot, _)| *slot)
            .filter(|_| {
                self.has_type_filter
                    || matches!(
                        hover,
                        Some(HeaderHit::FilterType | HeaderHit::SortMeta(DetailsColumn::Type))
                    )
            });
        // The column being dragged floats above the others.
        let dragged = |label: &&Label| label.column.is_some() && label.column == self.dragging;
        let labels = prepaint.labels.iter();
        for label in labels
            .clone()
            .filter(|label| !dragged(label))
            .chain(labels.filter(dragged))
        {
            if dragged(&label) {
                let pill = Slot::new(label.slot.x, 3.0 * z, label.slot.w, band.h - 6.0 * z);
                let pill = pill.to_bounds(bounds.origin);
                let corners = gpui::Corners::all(px(6.0 * z));
                window.paint_drop_shadows(pill, corners, &kit::pill_shadow(ink.dark));
                paint_rounded(window, pill, 6.0 * z, kit::raised_card(cx));
            }
            let _ = label.line.paint(
                bounds.origin + point(px(label.text_x), px(0.0)),
                px(band.h),
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if label.active && label.slot.w > 28.0 * z {
                let left = label.text_x + line_width(&label.line) + 5.0 * z;
                let edge = CHEVRON * z;
                let glyph = Slot::new(left, middle - edge * 0.5, edge, edge);
                paint_svg_turned(
                    window,
                    cx,
                    glyph.to_bounds(bounds.origin),
                    AtlasIcon::CaretDown.path(),
                    ink.fg,
                    prepaint.turn * 0.5,
                );
            }
        }

        if let Some(slot) = filter {
            let button = Slot::new(slot.x, middle - 11.0 * z, slot.w, 22.0 * z);
            let button = button.to_bounds(bounds.origin);
            if self.has_type_filter {
                paint_rounded(window, button, 6.0 * z, ink.accent.opacity(0.16));
            } else if hover == Some(HeaderHit::FilterType) {
                paint_rounded(window, button, 6.0 * z, ink.pressed);
            }
            let glyph = Bounds::centered_at(button.center(), size(px(13.0 * z), px(13.0 * z)));
            let color = if self.has_type_filter {
                ink.accent
            } else {
                ink.muted
            };
            paint_svg_icon(window, cx, glyph, AtlasIcon::Funnel.path(), color);
        }

        for (slot, hit) in &prepaint.targets {
            if !matches!(hit, HeaderHit::ResizeName | HeaderHit::ResizeMeta(_)) {
                continue;
            }
            let hovered = hover == Some(*hit);
            let (w, inset) = if hovered { (2.0, 6.0) } else { (1.0, 9.0) };
            let x = slot.x + (RESIZE_HALF - w * 0.5) * z;
            let grip = Slot::new(x, inset * z, w * z, band.h - 2.0 * inset * z);
            let color = if hovered { ink.accent } else { ink.hairline };
            paint_rounded(window, grip.to_bounds(bounds.origin), z, color);
        }
    }

    fn listen(
        &self,
        bounds: Bounds<Pixels>,
        prepaint: &DetailsHeaderPrepaint,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let pane_id = self.pane;
        let (sort_col, sort_dir) = self.sort;
        let layout_snap = self.layout.clone();
        // A paint closure is rebuilt every frame; the gesture must survive it.
        let press_state = window.use_keyed_state(
            SharedString::from(format!("details-header-press-{}", pane_id.0)),
            cx,
            |_, _| Rc::new(RefCell::new(None::<HeaderPress>)),
        );
        let press = press_state.read(cx).clone();
        let hover_state = window.use_keyed_state(
            SharedString::from(format!("details-header-hover-{}", pane_id.0)),
            cx,
            |_, _| Rc::new(Cell::new(None::<HeaderHit>)),
        );
        let last_hover = hover_state.read(cx).clone();

        let Some(app_entity) = self.app.upgrade() else {
            return;
        };

        // Left down: resize or begin click/drag
        let press_dn = press.clone();
        let layout_dn = layout_snap.clone();
        let down_view = app_entity.clone();
        let down_hitbox = prepaint.hitbox.clone();
        let down_targets = prepaint.targets.clone();
        let visible = self.visible.clone();
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if !down_hitbox.is_hovered(window) {
                    return;
                }
                let pos = ev.position;
                if !bounds.contains(&pos) {
                    return;
                }
                let local_x = f32::from(pos.x - bounds.origin.x);
                let local_y = f32::from(pos.y - bounds.origin.y);

                if ev.button == MouseButton::Right {
                    cx.stop_propagation();
                    return;
                }
                if ev.button != MouseButton::Left {
                    return;
                }
                let Some(hit) = hit_first(&down_targets, local_x, local_y) else {
                    cx.stop_propagation();
                    return;
                };
                down_view.update(cx, |this, cx| {
                    if this.state.focused_tile != pane_id {
                        this.activate_tab(pane_id);
                        cx.notify();
                    }
                });
                match hit {
                    HeaderHit::SelectAll => down_view.update(cx, |this, cx| {
                        if let Some(tab) = this.state.tab_states.get_mut(&pane_id) { tab.selection.toggle_all_visible(&visible); }
                        this.notify_pane(pane_id, cx);
                    }),
                    HeaderHit::FilterType => down_view.update(cx, |this, cx| {
                        this.open_type_filter_menu(pane_id, point(pos.x, bounds.bottom()), window, cx);
                    }),
                    HeaderHit::ResizeName => {
                        let start_width = layout_dn.name_right;
                        down_view.update(cx, move |this, _| {
                            this.col_resize = Some(ColResizeState {
                                col: "name",
                                pane: pane_id,
                                start_x: f32::from(pos.x),
                                start_width,
                            });
                        });
                    }
                    HeaderHit::ResizeMeta(column) => {
                        let start_width = layout_dn
                            .columns
                            .iter()
                            .find(|col| col.column == column)
                            .map(|col| col.w)
                            .unwrap_or(0.0);
                        down_view.update(cx, move |this, _| {
                            this.col_resize = Some(ColResizeState {
                                col: column.key(),
                                pane: pane_id,
                                start_x: f32::from(pos.x),
                                start_width,
                            });
                        });
                    }
                    HeaderHit::SortName | HeaderHit::SortMeta(_) => {
                        *press_dn.borrow_mut() = Some(HeaderPress {
                            hit,
                            start_screen_x: f32::from(pos.x),
                            moved: false,
                            start_order: down_view.read(cx).details_prefs_for(pane_id).order,
                            grab_x: layout_dn.columns.iter().find(|c| matches!(hit, HeaderHit::SortMeta(column) if column == c.column))
                                .map_or(0.0, |c| local_x - c.x),
                        });
                    }
                }
                cx.stop_propagation();
            });

        // Right-click Type filter (needs Window)
        let right_targets = prepaint.targets.clone();
        let right_view = app_entity.clone();
        let right_hitbox = prepaint.hitbox.clone();
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble || ev.button != MouseButton::Right {
                return;
            }
            if !right_hitbox.is_hovered(window) {
                return;
            }
            let pos = ev.position;
            if !bounds.contains(&pos) {
                return;
            }
            let local_x = f32::from(pos.x - bounds.origin.x);
            if !matches!(
                hit_first(&right_targets, local_x, f32::from(pos.y - bounds.origin.y)),
                Some(HeaderHit::SortMeta(DetailsColumn::Type) | HeaderHit::FilterType)
            ) {
                return;
            }
            right_view.update(cx, |this, cx| {
                this.open_type_filter_menu(pane_id, pos, window, cx);
            });
            cx.stop_propagation();
        });

        // Move: live column reorder
        let press_mv = press.clone();
        let move_view = app_entity.clone();
        let move_targets = prepaint.targets.clone();
        let move_hitbox = prepaint.hitbox.clone();
        window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let hover = if move_hitbox.is_hovered(window) {
                hit_first(
                    &move_targets,
                    f32::from(ev.position.x - bounds.left()),
                    f32::from(ev.position.y - bounds.top()),
                )
            } else {
                None
            };
            if last_hover.replace(hover) != hover {
                move_view.update(cx, |this, cx| this.notify_pane(pane_id, cx));
            }
            let mut press = press_mv.borrow_mut();
            if let Some(p) = press.as_mut() {
                let dx = (f32::from(ev.position.x) - p.start_screen_x).abs();
                if dx > 4.0 {
                    p.moved = true;
                    if let HeaderHit::SortMeta(column) = p.hit {
                        let local_x = f32::from(ev.position.x - bounds.origin.x);
                        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
                        move_view.update(cx, |this, cx| {
                            this.col_drag_grab_x = p.grab_x;
                            this.col_drag_pane = Some(pane_id);
                            this.reorder_details_live(pane_id, column, local_x, zoom);
                            this.notify_pane(pane_id, cx);
                        });
                    }
                }
            }
        });

        // Up: sort click or finish reorder
        let press_up = press.clone();
        let up_view = app_entity.clone();
        window.on_mouse_event::<MouseUpEvent>(move |ev, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            let Some(p) = press_up.borrow_mut().take() else {
                return;
            };
            if p.moved {
                up_view.update(cx, |this, cx| {
                    if this.col_dragging.is_some() {
                        this.finish_details_reorder();
                        this.notify_all_panes(cx);
                    }
                });
                return;
            }
            let (col, next_dir) = match p.hit {
                HeaderHit::SortName => {
                    let next = if sort_col == SortColumn::Name && sort_dir == SortDir::Asc {
                        SortDir::Desc
                    } else {
                        SortDir::Asc
                    };
                    (SortColumn::Name, next)
                }
                HeaderHit::SortMeta(column) => {
                    let sort = sort_for_column(column);
                    let next = if sort_col == sort {
                        if sort_dir == SortDir::Asc {
                            SortDir::Desc
                        } else {
                            SortDir::Asc
                        }
                    } else if matches!(sort, SortColumn::Modified | SortColumn::Size) {
                        SortDir::Desc
                    } else {
                        SortDir::Asc
                    };
                    (sort, next)
                }
                _ => return,
            };
            up_view.update(cx, |this, cx| {
                this.activate_tab(pane_id);
                this.process_actions(vec![Action::SetSort { col, dir: next_dir }]);
                cx.notify();
            });
        });

        window.on_key_event::<KeyDownEvent>(move |ev, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || ev.keystroke.key != "escape" {
                return;
            }
            let mut gesture = press.borrow_mut();
            if !gesture.as_ref().is_some_and(|p| p.moved) {
                return;
            }
            let Some(gesture) = gesture.take() else {
                return;
            };
            app_entity.update(cx, |this, cx| {
                let mut prefs = this.details_prefs_for(pane_id);
                prefs.order = gesture.start_order;
                this.set_details_prefs(pane_id, prefs);
                this.col_dragging = None;
                this.col_drag_pane = None;
                this.notify_all_panes(cx);
            });
            cx.stop_propagation();
        });
    }
}
