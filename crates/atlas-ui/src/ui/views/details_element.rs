//! Body of the Details view: one element paints every row of the table.
//!
//! Rows are placed by arithmetic, only those on screen are built, and `DetailsHitModel`
//! answers every pointer question with the rows that were really painted.

use crate::app::{App, DetailsColumn, DetailsHitModel};
use crate::ui::dg::motion::{PresenceMotion, RowMotion};
use crate::ui::drag_hover::{
    DragHoverCommand, DragHoverDropCommand, DragHoverId, DragHoverKind, DragHoverTarget,
};
use crate::ui::file_icons::FileIcon;
use crate::ui::icons::AtlasIcon;
use crate::ui::kit::{self, Ink};
use crate::ui::selection_checkbox::{self, CheckState};
use crate::ui::surface::{
    line_width, paint_rounded_corners, paint_svg_icon, shape_name, shape_text,
    shape_text_truncated, tabular,
};
use crate::ui::views::details::{
    DetailsRowLayout, CELL_PAD, CELL_TEXT, CHECK_X, ICON_X, NAME_TEXT, ROW_INSET, TABLE_ICON,
};
use atlas_model::file_entry::FileKind;
use atlas_model::grouping::is_virtual_cell;
use atlas_model::pane::TabId;
use gpui::ColorExt as _;
use gpui::{
    point, px, size, App as GpuiApp, Bounds, Corners, DispatchPhase, Element, ElementId, Font,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, Pixels, SharedString, Style, TextAlign, WeakEntity, Window,
};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

pub(crate) struct DetailsBodyElement {
    pub pane: TabId,
    pub app: WeakEntity<App>,
    /// Entry of each row; group headings hold a virtual cell.
    pub visible: Arc<Vec<usize>>,
    pub row_h: f32,
    pub scroll: gpui::ScrollHandle,
    pub layout: DetailsRowLayout,
    /// Fill of a selected row and the ink on it.
    pub selection: (Hsla, Hsla),
    pub focused: bool,
    pub zoom: f32,
    pub font: Font,
    /// Column following the pointer.
    pub dragging: Option<DetailsColumn>,
}

#[derive(Clone)]
struct TableRow {
    row: usize,
    entry: usize,
    path: PathBuf,
    name: SharedString,
    cells: Vec<(DetailsColumn, SharedString)>,
    icon: FileIcon,
    /// Place in the scrolled content, motion included.
    y: f32,
    hidden: bool,
    symlink: bool,
    selected: bool,
    cursor: bool,
    hovered: bool,
    /// Files dragged over this folder are about to open it.
    blinking: bool,
    editing: bool,
    /// The selection goes on in the row above, in the row below.
    joins: (bool, bool),
    checked_at: Option<Instant>,
    opacity: f32,
    /// False while a removed row fades out.
    interactive: bool,
}

pub(crate) struct DetailsBodyPrepaint {
    hitbox: Hitbox,
    rows: Vec<TableRow>,
    span: Range<usize>,
}

/// Changes whenever rows must land at once instead of gliding: another folder,
/// another filter, another search.
pub(crate) fn row_content_epoch(
    tab: &atlas_model::tab::TabState,
    types: Option<&std::collections::HashSet<String>>,
) -> u64 {
    let mut epoch = std::collections::hash_map::DefaultHasher::new();
    tab.appear_seq.hash(&mut epoch);
    tab.filter.hash(&mut epoch);
    tab.search.query.hash(&mut epoch);
    tab.search.generation.hash(&mut epoch);
    tab.show_files.hash(&mut epoch);
    tab.show_folders.hash(&mut epoch);
    let mut types: Vec<_> = types.into_iter().flatten().collect();
    types.sort();
    types.hash(&mut epoch);
    epoch.finish()
}

impl IntoElement for DetailsBodyElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl DetailsBodyElement {
    fn state_key(&self, what: &str) -> SharedString {
        SharedString::from(format!("details-{what}-{}", self.pane.0))
    }

    /// Rows on screen at their resting place, read from the app's state.
    fn collect(&self, span: Range<usize>, short_dates: bool, app: &App) -> Vec<TableRow> {
        let Some(tab) = app.state.tab_states.get(&self.pane) else {
            return Vec::new();
        };
        let selected = |row: usize| {
            self.visible
                .get(row)
                .is_some_and(|entry| tab.selection.selected.contains(entry))
        };
        span.filter_map(|row| {
            let entry = *self.visible.get(row)?;
            let file = tab.entries.get(entry)?;
            let path = file.path();
            let cells = self
                .layout
                .columns
                .iter()
                .map(|column| {
                    let text = match column.column {
                        DetailsColumn::Size => super::details::entry_display_size(file),
                        DetailsColumn::Modified if short_dates => file
                            .modified
                            .map(crate::ui::humanize::format_date_short)
                            .unwrap_or_default(),
                        DetailsColumn::Modified => super::details::entry_display_date(file),
                        DetailsColumn::Type => super::details::entry_type_label(file),
                    };
                    (column.column, text.into())
                })
                .collect();
            Some(TableRow {
                row,
                entry,
                name: file.shown_name().into_owned().into(),
                cells,
                icon: app.row_icon_for_entry(&path, &file.kind(), file.extension().as_deref()),
                y: row as f32 * self.row_h,
                hidden: file.is_hidden(),
                symlink: file.is_symlink(),
                selected: selected(row),
                cursor: tab.selection.keyboard_cursor == Some(entry),
                hovered: app.details_hover == Some((self.pane, entry)),
                blinking: matches!(file.kind(), FileKind::Dir)
                    && app.drag_hover.blink_id.as_ref()
                        == Some(&DragHoverId::Folder(self.pane, path.clone())),
                editing: super::rename::active_input(app, self.pane, entry).is_some(),
                joins: (row > 0 && selected(row - 1), selected(row + 1)),
                checked_at: None,
                opacity: 1.0,
                interactive: true,
                path,
            })
        })
        .collect()
    }

    /// The whole column shortens its dates at once, when the longest would be cut.
    fn short_dates(&self, window: &Window) -> bool {
        self.layout
            .columns
            .iter()
            .find(|column| column.column == DetailsColumn::Modified)
            .is_some_and(|column| {
                let longest = crate::ui::humanize::longest_date();
                let size = px(CELL_TEXT * self.zoom);
                let line = shape_text(
                    &longest,
                    &tabular(&self.font),
                    size,
                    Hsla::default(),
                    window,
                );
                line_width(&line) > column.w - CELL_PAD * self.zoom
            })
    }

    /// Folders on screen take dropped files and open when the drag lingers on them.
    fn register_drop_targets(
        &self,
        rows: &[TableRow],
        model: &DetailsHitModel,
        visible: Bounds<Pixels>,
        dragging: bool,
        app: &mut App,
    ) {
        let pane = self.pane;
        app.pending_drag_hover_targets
            .retain(|target| !matches!(target.id, DragHoverId::Folder(tab, _) if tab == pane));
        if !dragging {
            return;
        }
        let folders: Vec<_> = {
            let Some(tab) = app.state.tab_states.get(&pane) else {
                return;
            };
            rows.iter()
                .filter(|row| {
                    tab.entries
                        .get(row.entry)
                        .is_some_and(|file| matches!(file.kind(), FileKind::Dir))
                })
                .map(|row| DragHoverTarget {
                    id: DragHoverId::Folder(pane, row.path.clone()),
                    bounds: self.pill(model.row_bounds(row.row)).intersect(&visible),
                    kind: DragHoverKind::Folder,
                    command: DragHoverCommand::NavigatePathIn(pane, row.path.clone()),
                    drop_command: Some(DragHoverDropCommand::TransferTo(row.path.clone())),
                })
                .collect()
        };
        for target in folders {
            app.register_drag_hover_target(target);
        }
    }

    /// What a row fills when it is hovered or selected.
    fn pill(&self, row: Bounds<Pixels>) -> Bounds<Pixels> {
        let inset = px(ROW_INSET * self.zoom);
        Bounds::new(
            row.origin + point(inset, px(0.0)),
            size((row.size.width - inset * 2.0).max(px(0.0)), row.size.height),
        )
    }

    /// Hairlines belong to the table, not to its rows: they stay put while files trade
    /// places, and step aside for a hovered or selected row.
    fn paint_rules(
        &self,
        prepaint: &DetailsBodyPrepaint,
        bounds: Bounds<Pixels>,
        ink: &Ink,
        window: &mut Window,
    ) {
        let filled: Vec<usize> = prepaint
            .rows
            .iter()
            .filter(|row| row.interactive && (row.selected || row.hovered || row.blinking))
            .map(|row| row.row)
            .collect();
        let plain = |row: usize| {
            self.visible
                .get(row)
                .is_some_and(|entry| !is_virtual_cell(*entry))
                && !filled.contains(&row)
        };
        let left = bounds.left() + px(ICON_X * self.zoom);
        let width = bounds.right() - px(CHECK_X * self.zoom) - left;
        for row in prepaint.span.clone() {
            if plain(row) && plain(row + 1) {
                let y = bounds.top() + px((row + 1) as f32 * self.row_h - 1.0);
                window.paint_quad(gpui::fill(
                    Bounds::new(point(left, y), size(width.max(px(0.0)), px(1.0))),
                    ink.hairline.opacity(0.75),
                ));
            }
        }
    }

    fn paint_row(
        &self,
        row: &TableRow,
        at: Bounds<Pixels>,
        ink: &Ink,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let z = self.zoom;
        let pill = self.pill(at);
        let radius = px(kit::ROW_RADIUS * z);
        let selected = row.selected;
        let (fg, muted) = if selected {
            (self.selection.1, self.selection.1.opacity(0.9))
        } else {
            (ink.fg, ink.muted)
        };
        if selected {
            let corners = kit::run_corners(row.joins.0, row.joins.1, radius);
            paint_rounded_corners(window, pill, corners, self.selection.0);
        } else if row.blinking {
            paint_rounded_corners(window, pill, Corners::all(radius), ink.accent.opacity(0.22));
        } else if row.hovered {
            paint_rounded_corners(window, pill, Corners::all(radius), ink.hover);
        }
        if row.cursor && !row.selected {
            window.paint_quad(
                gpui::outline(pill, ink.accent.opacity(0.65), Default::default())
                    .corner_radii(Corners::all(radius)),
            );
        }
        if row.interactive {
            crate::ui::operation_feedback::paint_file_feedback(
                &self.app,
                &row.path,
                pill,
                ink.accent,
                kit::ROW_RADIUS * z,
                window,
                cx,
            );
        }

        window.with_element_opacity(
            row.hidden.then_some(super::rename::HIDDEN_OPACITY),
            |window| {
                let art = self.paint_icon(row, at, ink, muted, window, cx);
                if row.symlink {
                    let badge = if selected {
                        self.selection.0
                    } else {
                        kit::raised_card(cx)
                    };
                    window.paint_layer(art, |window| {
                        super::rename::paint_symlink_badge(window, cx, art, badge, fg);
                    });
                }
                let room = self
                    .layout
                    .name_col_w
                    .min(f32::from(at.size.width) - self.layout.name_x);
                if room > 15.0 * z {
                    let slot = Bounds::new(
                        point(at.left() + px(self.layout.name_x), at.top()),
                        size(px(room), at.size.height),
                    );
                    if !row.editing {
                        let size = px(NAME_TEXT * z);
                        let line = shape_name(&row.name, &self.font, size, fg, room, window);
                        let _ = line.paint(
                            slot.origin,
                            slot.size.height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                }
                self.paint_cells(row, at, selected, muted, window, cx);
            },
        );

        if selected || row.hovered {
            let state = if selected {
                CheckState::Checked
            } else {
                CheckState::Empty
            };
            let edge = selection_checkbox::ROW_SIZE * z;
            selection_checkbox::paint(
                window,
                cx,
                point(at.left() + px(CHECK_X * z + edge * 0.5), at.center().y),
                edge,
                state,
                selected && self.focused,
                row.checked_at,
            );
        }
    }

    fn paint_icon(
        &self,
        row: &TableRow,
        at: Bounds<Pixels>,
        ink: &Ink,
        muted: Hsla,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> Bounds<Pixels> {
        let edge = TABLE_ICON * self.zoom;
        let left = at.left() + px((ICON_X + TABLE_ICON * 0.5) * self.zoom);
        let slot = Bounds::centered_at(point(left, at.center().y), size(px(edge), px(edge)));
        match &row.icon {
            FileIcon::PreviewTexture(texture) => {
                return crate::ui::thumbs::paint_preview(window, texture, slot, ink.hairline);
            }
            FileIcon::IconTexture(texture) => {
                let texture = texture.for_size(edge);
                let _ = window.paint_image(slot, slot, Corners::default(), texture, 0, false);
            }
            FileIcon::Builtin { kind, .. } => {
                let glyph = if matches!(kind, FileKind::Dir) {
                    AtlasIcon::Folder
                } else {
                    AtlasIcon::File
                };
                paint_svg_icon(window, cx, slot, glyph.path(), muted);
            }
        }
        slot
    }

    /// Size, date and kind. The column being dragged slides over the others.
    fn paint_cells(
        &self,
        row: &TableRow,
        at: Bounds<Pixels>,
        selected: bool,
        color: Hsla,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let z = self.zoom;
        let font = tabular(&self.font);
        let mut columns = self.layout.columns.clone();
        columns.sort_by_key(|column| self.dragging == Some(column.column));
        for column in columns {
            let w = column
                .w
                .min(f32::from(at.size.width) - ROW_INSET * z - column.x);
            // Sizes end together, so that the largest stands out.
            let ends = column.column == DetailsColumn::Size;
            let room = w - (CELL_PAD + if ends { 4.0 } else { 0.0 }) * z;
            let Some((_, text)) = row
                .cells
                .iter()
                .find(|(kind, _)| *kind == column.column)
                .filter(|_| column.opacity > 0.0)
            else {
                continue;
            };
            let left = at.left() + px(column.x);
            if self.dragging == Some(column.column) {
                let fill = if selected {
                    self.selection.0
                } else {
                    kit::raised_card(cx)
                };
                window.paint_quad(gpui::fill(
                    Bounds::new(point(left, at.top()), size(px(column.w), at.size.height)),
                    fill,
                ));
            }
            let line = shape_text_truncated(
                text,
                &font,
                px(CELL_TEXT * z),
                color.opacity(column.opacity),
                room.max(0.0),
                window,
            );
            let inset = if ends {
                w - CELL_PAD * z - line_width(&line)
            } else {
                CELL_PAD * z
            };
            let _ = line.paint(
                point(left + px(inset), at.top()),
                at.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    /// One set of listeners for the whole table.
    fn listen(&self, hitbox: Hitbox, window: &mut Window, cx: &mut GpuiApp) {
        let pane = self.pane;
        super::row::follow_pointer(
            self.app.clone(),
            pane,
            hitbox.clone(),
            hitbox.origin,
            |app| &mut app.details_hover,
            move |app, at| app.details_entry_at(pane, at),
            window,
            cx,
        );

        let app = self.app.clone();
        let gutter = px(ROW_INSET * self.zoom)..px((ICON_X - 2.0) * self.zoom);
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let handled = app.update(cx, |app, cx| {
                let Some(left) = app
                    .details_hit
                    .get(&pane)
                    .filter(|model| model.bounds.contains(&ev.position))
                    .map(|model| model.bounds.left())
                else {
                    return false;
                };
                let hit = app.details_entry_at(pane, ev.position);
                match ev.button {
                    MouseButton::Left => {
                        // The checkbox adds to the selection or takes away from it.
                        let on_check = hit.is_some() && gutter.contains(&(ev.position.x - left));
                        app.details_left_mouse_down(
                            pane,
                            hit,
                            ev.position,
                            ev.modifiers.shift,
                            ev.modifiers.control || ev.modifiers.platform || on_check,
                            if on_check { 1 } else { ev.click_count },
                            cx,
                        );
                    }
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

impl Element for DetailsBodyElement {
    type RequestLayoutState = ();
    type PrepaintState = DetailsBodyPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(self.state_key("body")))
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
        crate::perf::count("details.element.layout");
        let mut style = Style::default();
        style.position = gpui::Position::Absolute;
        style.inset = gpui::Edges::all(px(0.0).into());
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
    ) -> DetailsBodyPrepaint {
        let _perf = crate::perf::span("details.element.prepaint");
        crate::perf::count("details.element.prepaint");
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let empty = |hitbox| DetailsBodyPrepaint {
            hitbox,
            rows: Vec::new(),
            span: 0..0,
        };
        // A pane folding away is not worth shaping text for.
        if bounds.size.width < px(12.0) || bounds.size.height < px(12.0) {
            return empty(hitbox);
        }
        let Some(app_entity) = self.app.upgrade() else {
            return empty(hitbox);
        };
        let pane = self.pane;
        let row_h = self.row_h;
        let tracked = self.scroll.bounds();
        let viewport = if tracked.size.width > px(1.0) && tracked.size.height > px(1.0) {
            tracked
        } else {
            bounds
        };
        // Smooth scrolling moves on after render: only the offset of this very pass
        // tells which rows are on screen.
        let scroll_y = (-f32::from(self.scroll.offset().y)).max(0.0);
        let viewport_h = f32::from(viewport.size.height);
        let (start, end) = crate::ui::dg::scroll::live_span(
            scroll_y,
            scroll_y + viewport_h,
            row_h,
            2,
            self.visible.len(),
        );

        let has_drag = cx.has_active_drag();
        let now = Instant::now();
        let short_dates = self.short_dates(window);
        let (mut rows, epoch, instant) = {
            let app = app_entity.read(cx);
            let tab = app.state.tab_states.get(&pane);
            let epoch = tab.map_or(0, |tab| row_content_epoch(tab, app.type_filters.get(&pane)));
            let filtering =
                tab.is_some_and(|tab| tab.search.is_filtering() || !tab.filter.trim().is_empty());
            let instant = cx.reduce_motion()
                || filtering
                || app.rubber.is_some()
                || app.rename_edit.is_some()
                || app.is_drag_active(has_drag);
            (self.collect(start..end, short_dates, app), epoch, instant)
        };

        let motion = window.use_keyed_state(self.state_key("row-motion"), cx, |_, _| {
            RowMotion::<PathBuf>::new(epoch, [0.0; 3])
        });
        let targets: Vec<_> = rows
            .iter()
            .map(|row| (row.path.clone(), row.row, row.y))
            .collect();
        let (places, moving) = motion.update(cx, |motion, _| {
            motion.sample(&targets, epoch, [scroll_y, row_h, viewport_h], instant, now)
        });
        if moving {
            for (row, (_, y, opacity)) in rows.iter_mut().zip(places) {
                row.y = y;
                row.opacity = opacity;
                row.joins = (false, false);
            }
        }

        let feedback = window.use_keyed_state(self.state_key("checks"), cx, |_, _| {
            selection_checkbox::SelectionFeedback::<PathBuf>::default()
        });
        let selection: Vec<_> = rows
            .iter()
            .map(|row| (row.path.clone(), row.selected))
            .collect();
        let checked = feedback.update(cx, |feedback, _| feedback.sample(&selection, now));
        for (row, checked_at) in rows.iter_mut().zip(checked) {
            row.checked_at = checked_at;
        }

        let model = DetailsHitModel {
            bounds: viewport,
            scroll_y,
            row_h,
            visible: self.visible.clone(),
            start_idx: start,
            end_idx: end,
            total_count: self.visible.len(),
            presented_rows: if moving {
                rows.iter().map(|row| (row.row, row.y)).collect()
            } else {
                Vec::new()
            },
            name_right: Some(viewport.left() + px(self.layout.name_x + self.layout.name_col_w)),
        };
        let on_screen = viewport.intersect(&window.content_mask().bounds);
        app_entity.update(cx, |app, cx| {
            let dragging = app.is_drag_active(has_drag);
            self.register_drop_targets(&rows, &model, on_screen, dragging, app);
            app.details_hit.insert(pane, model);
            app.pane_view_bounds.insert(pane, viewport);
            app.refresh_rubber_for_pane(pane, cx);
            super::details::prime_details_file_icons_range(app, pane, &self.visible, start, end);
        });

        let presence = window.use_keyed_state(self.state_key("presence"), cx, |_, _| {
            PresenceMotion::<PathBuf, TableRow>::new()
        });
        let epoch = crate::ui::dg::motion::presentation_epoch(
            epoch,
            &[scroll_y, viewport_h, row_h, f32::from(bounds.size.width)],
        );
        let (samples, fading) = presence.update(cx, |presence, _| {
            let rows = rows.into_iter().map(|row| (row.path.clone(), row));
            presence.sample(rows.collect(), epoch, instant, now)
        });
        if moving || fading {
            window.request_animation_frame();
        }
        let rows = samples
            .into_iter()
            .map(|sample| {
                let mut row = sample.value;
                row.opacity *= sample.opacity;
                row.interactive = sample.interactive;
                if !sample.interactive {
                    row.cursor = false;
                    row.hovered = false;
                    row.blinking = false;
                }
                row
            })
            .collect();
        DetailsBodyPrepaint {
            hitbox,
            rows,
            span: start..end,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        prepaint: &mut DetailsBodyPrepaint,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let _perf = crate::perf::span("details.element.paint");
        crate::perf::count("details.element.paint");
        if prepaint.rows.is_empty() {
            return;
        }
        let ink = kit::ink(cx);
        self.paint_rules(prepaint, bounds, &ink, window);
        for row in &prepaint.rows {
            let at = Bounds::new(
                bounds.origin + point(px(0.0), px(row.y)),
                size(bounds.size.width, px(self.row_h)),
            );
            let opacity = row.opacity * super::rename::cut_path_opacity(&self.app, &row.path, cx);
            window.with_element_opacity(Some(opacity), |window| {
                window.paint_layer(at, |window| self.paint_row(row, at, &ink, window, cx));
            });
        }
        self.listen(prepaint.hitbox.clone(), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filtering_and_clearing_land_immediately_and_fully_readable() {
        let mut tab = atlas_model::tab::TabState::default();
        let now = Instant::now();
        let viewport = [0.0, 24.0, 400.0];
        let full = [("a", 0, 0.0), ("b", 1, 24.0)];
        let epoch = row_content_epoch(&tab, None);
        let mut motion = crate::ui::dg::motion::RowMotion::new(epoch, viewport);
        motion.sample(&full, epoch, viewport, false, now);
        tab.filter = "b".into();
        let filtered_epoch = row_content_epoch(&tab, None);
        let (rows, running) = motion.sample(&[("b", 0, 0.0)], filtered_epoch, viewport, false, now);
        assert!(!running);
        assert_eq!(rows, [(0, 0.0, 1.0)]);
        tab.filter.clear();
        let (rows, running) =
            motion.sample(&full, row_content_epoch(&tab, None), viewport, false, now);
        assert!(!running);
        assert_eq!(rows, [(0, 0.0, 1.0), (1, 24.0, 1.0)]);
        let types = std::collections::HashSet::from(["Images".into()]);
        assert_ne!(row_content_epoch(&tab, Some(&types)), epoch);
        tab.search.query = "new".into();
        assert_ne!(row_content_epoch(&tab, None), epoch);
    }
}
