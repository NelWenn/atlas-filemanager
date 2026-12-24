//! Columns view: every open folder has its column, each column scrolls on its own, and the
//! strip of columns scrolls sideways.
//!
//! One element paints the columns. Rows are placed by arithmetic, and `miller_row_rects` holds
//! the rectangles that were really painted.

use super::row::{self, FileRow, RowInk};
use crate::app::{App, RubberTarget};
use crate::input::action::Action;
use crate::ui::dg::motion::{
    presentation_epoch, ColumnReveal, PresenceMotion, PresenceSample, RowMotion,
};
use crate::ui::dg::scroll::{apply_deferred, live_span};
use crate::ui::drag_hover::{
    DragHoverCommand, DragHoverDropCommand, DragHoverId, DragHoverKind, DragHoverTarget,
};
use crate::ui::file_icons::FileIconRef;
use crate::ui::icons::AtlasIcon;
use crate::ui::kit;
use crate::ui::root::ctrl_scroll;
use crate::ui::surface::{line_width, paint_svg_icon, shape_text, shape_text_truncated};
use crate::ui::views::details::{CELL_TEXT, NAME_TEXT, ROW_INSET};
use atlas_model::file_entry::{FileEntry, FileKind};
use atlas_model::pane::TabId;
use atlas_model::tab::{LoadState, MillerColumn};
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, point, px, size, AnyElement, App as GpuiApp, Bounds, ContentMask, Context, CursorStyle,
    DispatchPhase, Div, Entity, Font, Hitbox, HitboxBehavior, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollWheelEvent, SharedString, Stateful,
    TextAlign, WeakEntity, Window,
};
use gpui_component::scroll::ScrollableElement;
use gpui_component::ActiveTheme;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

/// The columns at zoom 1.
pub(crate) const MILLER_ROW_H: f32 = 26.0;
/// Air over the first row of a column.
pub(crate) const MILLER_TOP: f32 = 6.0;
const COL_W: f32 = 240.0;
const COL_MIN: f32 = 120.0;
const COL_MAX: f32 = 1200.0;
/// A column fitted to its names stops here, and only measures the longest ones.
const FIT_MAX: f32 = 480.0;
const FIT_SAMPLE: usize = 64;
/// Half the width of the handle over a column's edge.
const GRIP: f32 = 4.0;
/// From a column's edge to its icons: the first ones line up with the pane's title.
const ICON_X: f32 = 16.0;
const CARET: f32 = 12.0;
/// From a column's right edge to the middle of the chevrons, to the end of the names of
/// folders, and to the end of the names of files.
const CARET_X: f32 = 22.0;
const FOLDER_END: f32 = 32.0;
const FILE_END: f32 = 18.0;
/// A new column comes out of its parent over this distance.
const SLIDE: f32 = 14.0;

/// Where the icon of a row starts and its name stops.
fn label(row: Bounds<Pixels>, folder: bool, zoom: f32) -> (Pixels, Pixels) {
    let end = if folder { FOLDER_END } else { FILE_END };
    (row.left() + px(ICON_X * zoom), row.right() - px(end * zoom))
}

/// Column being resized, where the pointer took it, and its width then.
type Resizing = Entity<Option<(usize, f32, f32)>>;

struct MillerCanvas {
    pane: TabId,
    app: WeakEntity<App>,
    /// Left edge and width of each column in the strip, and its own scrolling.
    columns: Vec<(f32, f32, gpui::ScrollHandle)>,
    resizing: Resizing,
    selection: (Hsla, Hsla),
    zoom: f32,
    font: Font,
}

/// A column as it was painted, kept so that it can fade once its folder is closed.
struct ColumnPaint {
    index: usize,
    left: f32,
    width: f32,
    scroll_y: f32,
    /// How far a touchpad pulls the rows past the end of the column.
    pulled: f32,
    /// Changes with the folder shown.
    epoch: u64,
    folder: Option<PathBuf>,
    focused: bool,
    /// Files dragged over the column are about to open its folder.
    blinking: bool,
    /// What a column without rows says.
    status: Option<SharedString>,
    rows: Vec<ColumnRow>,
}

#[derive(Clone)]
struct ColumnRow {
    row: usize,
    entry: usize,
    /// Place in the scrolled column, motion included.
    y: f32,
    file: FileRow,
}

struct MillerPaint {
    hitbox: Hitbox,
    columns: Vec<PresenceSample<Rc<ColumnPaint>>>,
    /// The handle over the right edge of each column.
    grips: Vec<(usize, Hitbox)>,
}

fn column_status(column: &MillerColumn) -> Option<SharedString> {
    let text = match &column.load_state {
        LoadState::Loading | LoadState::NotLoaded
            if super::should_suppress_loading(&column.location) =>
        {
            return None;
        }
        LoadState::Loading | LoadState::NotLoaded => rust_i18n::t!("miller_loading"),
        LoadState::Error(error) if error.is_empty() => rust_i18n::t!("miller_error"),
        LoadState::Error(error) => crate::ui::humanize::reason(error),
        LoadState::Loaded if column.has_excluded_items || !column.entries.is_empty() => {
            rust_i18n::t!("view_all_items_hidden")
        }
        LoadState::Loaded => rust_i18n::t!("empty_folder"),
    };
    Some(text.into_owned().into())
}

impl MillerCanvas {
    /// The columns at rest, and the icons they need now or a screenful later.
    fn collect(&self, height: f32, epoch: u64, app: &App) -> (Vec<ColumnPaint>, Vec<FileIconRef>) {
        let mut icons = Vec::new();
        let Some(tab) = app.state.tab_states.get(&self.pane) else {
            return (Vec::new(), icons);
        };
        let (row_h, top) = (MILLER_ROW_H * self.zoom, MILLER_TOP * self.zoom);
        let columns = tab.miller.columns.iter().zip(&self.columns).enumerate();
        let columns = columns.map(|(index, (column, (left, width, scroll)))| {
            let visible = tab.miller_visible_indices(index);
            let scroll_y = (-f32::from(scroll.offset().y)).max(0.0);
            let from = scroll_y - top;
            let (start, end) = live_span(from, from + height, row_h, 2, visible.len());
            let ahead = (end - start).max(2);
            let near = start.saturating_sub(ahead)..(end + ahead).min(visible.len());
            icons.extend(
                visible[near]
                    .iter()
                    .filter_map(|entry| column.entries.get(*entry))
                    .map(row::icon_ref),
            );

            let selected = |row: usize| {
                visible
                    .get(row)
                    .is_some_and(|entry| column.selection.selected.contains(entry))
            };
            let focused = index == tab.miller.focused;
            let rows = (start..end).filter_map(|row| {
                let entry = *visible.get(row)?;
                Some(ColumnRow {
                    row,
                    entry,
                    y: top + row as f32 * row_h,
                    file: FileRow {
                        selected: selected(row),
                        cursor: focused && column.selection.keyboard_cursor == Some(entry),
                        hovered: app.miller_hover == Some((self.pane, (index, entry))),
                        joins: (row > 0 && selected(row - 1), selected(row + 1)),
                        ..FileRow::new(column.entries.get(entry)?, self.pane, app)
                    },
                })
            });
            let folder = column.location.fs_dir().map(|path| path.to_path_buf());
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (epoch, &column.location).hash(&mut hasher);
            ColumnPaint {
                index,
                left: *left,
                width: *width,
                scroll_y,
                pulled: scroll.stretch().y.into(),
                epoch: hasher.finish(),
                focused,
                blinking: folder.as_ref().is_some_and(|path| {
                    let blinking = app.drag_hover.blink_id.as_ref();
                    blinking == Some(&DragHoverId::Column(self.pane, path.clone()))
                }),
                status: visible.is_empty().then(|| column_status(column)).flatten(),
                rows: rows.collect(),
                folder,
            }
        });
        (columns.collect(), icons)
    }

    fn frame(&self, column: &ColumnPaint, strip: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            strip.origin + point(px(column.left), px(0.0)),
            size(px(column.width), strip.size.height),
        )
    }

    /// A row from edge to edge of its column.
    fn line(&self, column: &ColumnPaint, y: f32, frame: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            frame.origin + point(px(0.0), px(y - column.scroll_y + column.pulled)),
            size(frame.size.width, px(MILLER_ROW_H * self.zoom)),
        )
    }

    fn prepaint(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> Option<MillerPaint> {
        let _perf = crate::perf::span("miller_dg.prepaint");
        crate::perf::count("miller_dg.prepaint");
        let app_entity = self.app.upgrade()?;
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let pane = self.pane;
        let (height, row_h) = (f32::from(bounds.size.height), MILLER_ROW_H * self.zoom);
        let now = Instant::now();
        let ((mut columns, icons), epoch, instant) = {
            let app = app_entity.read(cx);
            let (epoch, instant) = row::settle(app, pane, cx);
            (self.collect(height, epoch, app), epoch, instant)
        };

        let mut running = false;
        for column in &mut columns {
            let epoch = column.epoch;
            let key = SharedString::from(format!("miller-rows-{}-{}", pane.0, column.index));
            let motion = window.use_keyed_state(key, cx, |_, _| {
                (
                    RowMotion::<PathBuf>::new(epoch, [0.0; 3]),
                    PresenceMotion::<PathBuf, ColumnRow>::new(),
                )
            });
            running |= motion.update(cx, |(places, presence), _| {
                let targets: Vec<_> = column
                    .rows
                    .iter()
                    .map(|row| (row.file.path.clone(), row.row, row.y))
                    .collect();
                let view = [column.scroll_y, row_h, height];
                let (at, moving) = places.sample(&targets, epoch, view, instant, now);
                if moving {
                    for (row, (_, y, _)) in column.rows.iter_mut().zip(at) {
                        row.y = y;
                        row.file.joins = (false, false);
                    }
                }
                let view = [column.scroll_y, row_h, height, column.width];
                let epoch = presentation_epoch(epoch, &view);
                let rows = std::mem::take(&mut column.rows).into_iter();
                let rows = rows.map(|row| (row.file.path.clone(), row)).collect();
                let (samples, fading) = presence.sample(rows, epoch, instant, now);
                let rows = samples.into_iter().map(|sample| {
                    let mut row = sample.value;
                    row.file.present(sample.opacity, sample.interactive);
                    row
                });
                column.rows = rows.collect();
                moving || fading
            });
        }

        let on_screen = bounds.intersect(&window.content_mask().bounds);
        let has_drag = cx.has_active_drag();
        app_entity.update(cx, |app, cx| {
            self.publish(&columns, bounds, on_screen, has_drag, app);
            app.refresh_rubber_for_pane(pane, cx);
            for icon in &icons {
                app.maybe_request_file_icon(icon);
            }
        });

        let grip = px(GRIP * self.zoom);
        let grips = columns
            .iter()
            .map(|column| {
                let edge = self.frame(column, bounds).top_right();
                let handle = Bounds::new(
                    edge - point(grip, px(0.0)),
                    size(grip * 2.0, bounds.size.height),
                );
                let handle = window.insert_hitbox(handle, HitboxBehavior::Normal);
                (column.index, handle)
            })
            .collect();

        let presence = window.use_keyed_state(("miller-columns", pane.0), cx, |_, _| {
            PresenceMotion::<usize, Rc<ColumnPaint>>::new()
        });
        let columns = columns
            .into_iter()
            .map(|column| (column.index, Rc::new(column)))
            .collect();
        let epoch = presentation_epoch(epoch, &[height, row_h]);
        let (columns, fading) = presence.update(cx, |presence, _| {
            presence.sample(columns, epoch, instant, now)
        });
        if running || fading {
            window.request_animation_frame();
        }
        Some(MillerPaint {
            hitbox,
            columns,
            grips,
        })
    }

    /// Leaves the painted rectangles to the pointer, the marquee, Quick Look and drops.
    fn publish(
        &self,
        columns: &[ColumnPaint],
        strip: Bounds<Pixels>,
        on_screen: Bounds<Pixels>,
        has_drag: bool,
        app: &mut App,
    ) {
        let pane = self.pane;
        app.pending_drag_hover_targets
            .retain(|target| !matches!(target.id, DragHoverId::Column(tab, _) if tab == pane));
        app.miller_column_bounds
            .retain(|(owner, _), _| *owner != pane);
        app.miller_row_rects
            .borrow_mut()
            .retain(|(owner, _), _| *owner != pane);
        let dragging = app.is_drag_active(has_drag);
        let mut folders = Vec::new();
        for column in columns {
            let frame = self.frame(column, strip);
            let shown = frame.intersect(&on_screen);
            app.miller_column_bounds.insert((pane, column.index), frame);
            if let Some(folder) = column.folder.as_ref().filter(|_| dragging) {
                app.register_drag_hover_target(DragHoverTarget {
                    id: DragHoverId::Column(pane, folder.clone()),
                    bounds: shown,
                    kind: DragHoverKind::Folder,
                    command: DragHoverCommand::NavigatePathIn(pane, folder.clone()),
                    drop_command: Some(DragHoverDropCommand::TransferTo(folder.clone())),
                });
            }
            let mut rects = Vec::with_capacity(column.rows.len());
            for row in column.rows.iter().filter(|row| row.file.interactive) {
                let line = self.line(column, row.y, frame).intersect(&shown);
                if line.is_empty() {
                    continue;
                }
                rects.push((row.entry, line));
                if row.file.folder {
                    folders.push((row.file.path.clone(), line));
                }
            }
            app.miller_row_rects
                .borrow_mut()
                .insert((pane, column.index), rects);
        }
        row::register_folders(app, pane, has_drag, folders);
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        columns: &[PresenceSample<Rc<ColumnPaint>>],
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let _perf = crate::perf::span("miller_dg.paint");
        crate::perf::count("miller_dg.paint");
        let z = self.zoom;
        let ink = kit::ink(cx);
        let pane_edge = window.content_mask().bounds.right();
        for sample in columns {
            let column = &sample.value;
            let frame = self.frame(column, bounds);
            // A new column shows at once and slides out of its parent. A closed one just fades.
            let (opacity, slide) = if sample.interactive {
                let left = 1.0 - sample.opacity;
                (1.0 - 0.6 * left, -SLIDE * z * left)
            } else {
                (sample.opacity, 0.0)
            };
            let with = RowInk {
                app: &self.app,
                ink,
                font: &self.font,
                // Only the column that has the keyboard shows the accent: the others show the
                // way to it.
                selection: if column.focused {
                    self.selection
                } else {
                    (ink.pressed, ink.fg)
                },
                zoom: z,
            };
            let mask = ContentMask {
                bounds: frame,
                fade_out: gpui::Edges {
                    top: px(column.scroll_y.min(18.0)),
                    ..Default::default()
                },
            };
            window.with_content_mask(Some(mask), |window| {
                window.with_element_opacity(Some(opacity), |window| {
                    if column.blinking {
                        window.paint_quad(gpui::fill(frame, ink.accent.opacity(0.08)));
                    }
                    // Against the pane's own edge there would be two lines.
                    if frame.right() < pane_edge - px(0.5) {
                        let edge = point(frame.right() - px(1.0), frame.top());
                        window.paint_quad(gpui::fill(
                            Bounds::new(edge, size(px(1.0), frame.size.height)),
                            ink.hairline,
                        ));
                    }
                    let frame = frame + point(px(slide), px(0.0));
                    if let Some(status) = &column.status {
                        self.paint_status(status, frame, ink.muted, window, cx);
                    }
                    for row in &column.rows {
                        let line = self.line(column, row.y, frame);
                        self.paint_row(row, line, &with, window, cx);
                    }
                });
            });
        }
    }

    fn paint_row(
        &self,
        row: &ColumnRow,
        line: Bounds<Pixels>,
        with: &RowInk,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let z = self.zoom;
        let inset = px(ROW_INSET * z);
        let pill = Bounds::new(
            line.origin + point(inset, px(0.0)),
            size(line.size.width - inset * 2.0, line.size.height),
        );
        let label = label(line, row.file.folder, z);
        row.file
            .paint(with, pill, label, window, cx, |muted, window, cx| {
                if row.file.folder {
                    let center = point(line.right() - px(CARET_X * z), line.center().y);
                    let caret = Bounds::centered_at(center, size(px(CARET * z), px(CARET * z)));
                    paint_svg_icon(window, cx, caret, AtlasIcon::CaretRight.path(), muted);
                }
            });
    }

    fn paint_status(
        &self,
        text: &str,
        frame: Bounds<Pixels>,
        color: Hsla,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let room = f32::from(frame.size.width) - 2.0 * ICON_X * self.zoom;
        let text_size = px(CELL_TEXT * self.zoom);
        let line = shape_text_truncated(text, &self.font, text_size, color, room, window);
        let at = point(frame.center().x - px(line_width(&line) * 0.5), frame.top());
        let _ = line.paint(at, frame.size.height, TextAlign::Left, None, window, cx);
    }

    /// One set of listeners for all the columns.
    fn listen(&self, painted: MillerPaint, window: &mut Window, cx: &mut GpuiApp) {
        let (pane, zoom) = (self.pane, self.zoom);
        let MillerPaint {
            hitbox,
            columns,
            grips,
        } = painted;
        let scrolled: f32 = columns.iter().map(|column| column.value.scroll_y).sum();
        row::follow_pointer(
            self.app.clone(),
            pane,
            hitbox.clone(),
            hitbox.origin - point(px(0.0), px(scrolled)),
            |app| &mut app.miller_hover,
            move |app, at| app.miller_row_at(pane, at),
            window,
            cx,
        );

        for (_, grip) in &grips {
            window.set_cursor_style(CursorStyle::ResizeColumn, grip);
        }
        if self.resizing.read(cx).is_some() {
            window.set_window_cursor_style(CursorStyle::ResizeColumn);
        }
        let (app, resizing) = (self.app.clone(), self.resizing.clone());
        window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, _, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let Some((column, from, width)) = *resizing.read(cx) else {
                return;
            };
            let held = ev.pressed_button == Some(MouseButton::Left);
            if !held {
                resizing.update(cx, |resizing, _| *resizing = None);
            }
            let _ = app.update(cx, |app, cx| {
                if held {
                    let width = width + (f32::from(ev.position.x) - from) / zoom;
                    let width = width.clamp(COL_MIN, COL_MAX);
                    app.miller_col_widths.insert((pane, column), width);
                }
                app.notify_pane(pane, cx);
            });
        });
        let (app, resizing) = (self.app.clone(), self.resizing.clone());
        window.on_mouse_event::<MouseUpEvent>(move |_, phase, _, cx| {
            if phase == DispatchPhase::Capture && resizing.read(cx).is_some() {
                resizing.update(cx, |resizing, _| *resizing = None);
                let _ = app.update(cx, |app, cx| app.notify_pane(pane, cx));
            }
        });

        let (app, resizing, font) = (self.app.clone(), self.resizing.clone(), self.font.clone());
        let widths: Vec<_> = self.columns.iter().map(|(_, width, _)| *width).collect();
        let surface = hitbox.clone();
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !surface.is_hovered(window) {
                return;
            }
            let grip = grips.iter().find(|(_, grip)| grip.is_hovered(window));
            if let Some((column, _)) = grip.filter(|_| ev.button == MouseButton::Left) {
                if ev.click_count >= 2 {
                    // Every column at once with Alt, like the Finder.
                    let only = (!ev.modifiers.alt).then_some(*column);
                    let _ = app.update(cx, |app, cx| {
                        app.fit_miller_columns(pane, only, &font, zoom, window);
                        app.notify_pane(pane, cx);
                    });
                } else if let Some(width) = widths.get(*column) {
                    let from = (*column, ev.position.x.into(), width / zoom);
                    resizing.update(cx, |resizing, _| *resizing = Some(from));
                    let _ = app.update(cx, |app, cx| app.notify_pane(pane, cx));
                }
                cx.stop_propagation();
                return;
            }
            let handled = app.update(cx, |app, cx| {
                let Some(column) = app.miller_column_at(pane, ev.position) else {
                    return false;
                };
                let row = app.miller_row_at(pane, ev.position).map(|(_, row)| row);
                match ev.button {
                    MouseButton::Left => app.miller_press(pane, column, row, ev, cx),
                    MouseButton::Right => {
                        app.miller_menu(pane, column, row, ev.position, window, cx);
                    }
                    _ => return false,
                }
                true
            });
            if handled.unwrap_or(false) {
                cx.stop_propagation();
            }
        });

        let app = self.app.clone();
        window.on_mouse_event::<ScrollWheelEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                return;
            }
            if ev.modifiers.control || ev.modifiers.platform {
                if let Some(app) = app.upgrade() {
                    ctrl_scroll(ev, pane, &app, window, cx);
                }
                return;
            }
            let delta = ev.delta.pixel_delta(px(1.0));
            if ev.modifiers.shift || delta.x.abs() > delta.y.abs() {
                return; // Sideways, the strip scrolls.
            }
            let over_column = app.update(cx, |app, cx| {
                let Some(column) = app.miller_column_at(pane, ev.position) else {
                    return false;
                };
                if let Some(scroll) = app.miller_scroll_handles.get(&(pane, column)) {
                    let base = scroll.0.borrow().base_handle.clone();
                    base.apply_scroll_delta(ev.delta, cx.background_executor().now());
                    app.notify_pane(pane, cx);
                }
                true
            });
            if over_column.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
    }
}

/// Width at zoom 1 that shows the longest names of a column whole.
fn fitted_width(entries: &[FileEntry], font: &Font, zoom: f32, window: &Window) -> f32 {
    let mut longest: Vec<&FileEntry> = entries.iter().collect();
    if longest.len() > FIT_SAMPLE {
        longest.select_nth_unstable_by_key(FIT_SAMPLE, |file| {
            std::cmp::Reverse(file.shown_name().chars().count())
        });
        longest.truncate(FIT_SAMPLE);
    }
    let text_size = px(NAME_TEXT * zoom);
    let names = longest.into_iter().map(|file| {
        let name = file.shown_name().into_owned();
        line_width(&shape_text(name, font, text_size, Hsla::default(), window))
    });
    let widest = names.fold(0.0_f32, f32::max);
    let folders = entries
        .iter()
        .any(|file| matches!(file.kind(), FileKind::Dir));
    let end = if folders { FOLDER_END } else { FILE_END };
    ((widest / zoom.max(0.01)).ceil() + ICON_X + row::NAME_X + end).clamp(COL_MIN, FIT_MAX)
}

/// Transparent drag source over every column. The press already selected the row, so a drag
/// carries the whole selection of its column.
fn miller_drag_layer(view: &Entity<App>, pane: TabId, resizing: Resizing) -> Stateful<Div> {
    let drag_view = view.clone();
    div()
        .id(("miller-drag-layer", pane.0))
        .absolute()
        .size_full()
        .on_drag_alt(move |_, cursor_style, window, cx| {
            // The edge of a column resizes it.
            if resizing.read(&*cx).is_some() {
                return crate::ui::drag::empty_any_drag(cx);
            }
            let hit = {
                let app = drag_view.read(&*cx);
                app.miller_row_at(pane, window.mouse_position())
                    .and_then(|(column, entry)| {
                        let shown = app
                            .state
                            .tab_states
                            .get(&pane)?
                            .miller
                            .columns
                            .get(column)?;
                        let file = shown.entries.get(entry)?;
                        let selected = shown.selection.selected.contains(&entry);
                        selected.then(|| (column, file.path()))
                    })
            };
            let Some((column, anchor)) = hit else {
                return crate::ui::drag::empty_any_drag(cx);
            };
            drag_view.update(cx, |app, _| {
                app.activate_tab(pane);
                if let Some(tab) = app.state.tab_states.get_mut(&pane) {
                    tab.miller.focused = column;
                }
            });
            // `None`: the selected paths are those of the focused column.
            crate::ui::drag::build_file_any_drag(&drag_view, None, anchor, cursor_style, window, cx)
        })
}

impl App {
    fn miller_column_at(&self, pane: TabId, at: Point<Pixels>) -> Option<usize> {
        self.miller_column_bounds
            .iter()
            .find(|((owner, _), bounds)| *owner == pane && bounds.contains(&at))
            .map(|((_, column), _)| *column)
    }

    /// Column and entry of the row under `at`, from the rectangles the last paint recorded.
    fn miller_row_at(&self, pane: TabId, at: Point<Pixels>) -> Option<(usize, usize)> {
        let column = self.miller_column_at(pane, at)?;
        let rects = self.miller_row_rects.borrow();
        let row = rects
            .get(&(pane, column))?
            .iter()
            .find(|(_, bounds)| bounds.contains(&at))?;
        Some((column, row.0))
    }

    fn miller_press(
        &mut self,
        pane: TabId,
        column: usize,
        row: Option<usize>,
        ev: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let shift = ev.modifiers.shift;
        let ctrl = ev.modifiers.control || ev.modifiers.platform;
        let in_group = row.is_some_and(|row| {
            let tab = self.state.tab_states.get(&pane);
            tab.and_then(|tab| tab.miller.columns.get(column))
                .map(|column| &column.selection.selected)
                .is_some_and(|selected| selected.len() > 1 && selected.contains(&row))
        });
        self.selection_left_mouse_down(
            RubberTarget::MillerColumn(pane, column),
            row,
            ev.position,
            shift,
            ctrl,
            ev.click_count,
            cx,
        );
        // A plain press opens the folder beside it. On a group, or where that would close
        // columns the row may be dragged to, only the release does.
        let opens = ev.click_count < 2 && !shift && !ctrl;
        if let Some(idx) = row.filter(|_| opens) {
            let tab = self.state.tab_states.get(&pane);
            let deepest = tab.is_some_and(|tab| column + 1 >= tab.miller.columns.len());
            if deepest && !in_group {
                self.process_actions([Action::MillerSelect {
                    tile: pane,
                    column,
                    idx,
                }]);
            }
        } else {
            self.settle_columns(pane);
        }
        self.notify_pane(pane, cx);
        cx.notify();
    }

    /// The menu of a row acts on the whole selection when the row is part of it; the menu of
    /// a column acts on its folder.
    fn miller_menu(
        &mut self,
        pane: TabId,
        column: usize,
        row: Option<usize>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_tab(pane);
        let Some(tab) = self.state.tab_states.get_mut(&pane) else {
            return;
        };
        let Some(shown) = tab.miller.columns.get_mut(column) else {
            return;
        };
        tab.miller.focused = column;
        if let Some(idx) = row {
            if shown.selection.selected.contains(&idx) {
                // Renaming acts on the row under the pointer.
                shown.selection.keyboard_cursor = Some(idx);
            } else {
                self.process_actions([Action::MillerSelect {
                    tile: pane,
                    column,
                    idx,
                }]);
            }
            let paths = self.miller_focused_selection_paths().unwrap_or_default();
            self.open_ctx_menu(paths, at, window, cx);
        } else if let Some(folder) = shown.location.fs_dir().map(|path| path.to_path_buf()) {
            self.open_background_ctx_menu(Some(folder), at, window, cx);
        }
        self.notify_pane(pane, cx);
        cx.notify();
    }

    /// Makes one column, or all of them, as wide as their names need.
    fn fit_miller_columns(
        &mut self,
        pane: TabId,
        only: Option<usize>,
        font: &Font,
        zoom: f32,
        window: &Window,
    ) {
        let Some(tab) = self.state.tab_states.get(&pane) else {
            return;
        };
        for (index, column) in tab.miller.columns.iter().enumerate() {
            if only.is_none_or(|only| only == index) {
                let width = fitted_width(&column.entries, font, zoom, window);
                self.miller_col_widths.insert((pane, index), width);
            }
        }
    }

    pub(crate) fn render_miller_dg(
        &mut self,
        pane: TabId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::perf::count("render.view.miller_dg");
        // The first column shows the pane's own folder.
        if let Some(location) = self.tab_data_for(pane).map(|tab| tab.location.clone()) {
            let tab = self.state.tab_states.get(&pane);
            let first = tab.and_then(|tab| tab.miller.columns.first());
            if first.map(|column| &column.location) != Some(&location) {
                self.process_actions([Action::MillerInit {
                    tile: pane,
                    location,
                }]);
            }
        }
        self.view_frame(pane, Self::miller_body, cx)
    }

    fn miller_body(
        &mut self,
        pane: TabId,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = self.state.tab_states.get(&pane) else {
            return div().into_any_element();
        };
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let (row_h, top) = (MILLER_ROW_H * zoom, MILLER_TOP * zoom);
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let focused = tab.miller.focused;
        let mut total = 0.0;
        let places: Vec<(f32, f32, usize)> = (0..tab.miller.columns.len())
            .map(|index| {
                let width = self.miller_col_widths.get(&(pane, index));
                let width = width.map_or(COL_W, |width| width.clamp(COL_MIN, COL_MAX)) * zoom;
                let left = total;
                total += width;
                (left, width, tab.miller_visible_indices(index).len())
            })
            .collect();

        let strip = window
            .use_keyed_state(("miller-strip", pane.0), cx, |_, _| {
                gpui::ScrollHandle::new()
            })
            .read(cx)
            .clone();
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        strip.set_smooth(ease, boost);
        let resizing = window.use_keyed_state(("miller-resize", pane.0), cx, |_, _| None);
        let held = resizing.read(cx).is_some();
        // The strip gives back the room of closed columns little by little, so that what is
        // on screen slides instead of jumping. In a pane of another width, it starts at rest.
        let scrolled = (total - width).max(0.0);
        let key = SharedString::from(format!("miller-room-{}-{width}", pane.0));
        let spring = crate::ui::motion::TABLE_SPRING;
        let still = cx.reduce_motion() || held;
        let scrolled = kit::glide(key, scrolled, spring, still, window, cx);
        let strip_w = total.max(width + scrolled);
        if !held {
            let now = Instant::now();
            let offset = (-f32::from(strip.offset().x)).max(0.0);
            let (_, instant) = row::settle(self, pane, cx);
            let column = |index: usize| {
                let (left, wide, _) = places.get(index).copied().unwrap_or_default();
                // What the selected folder contains stays in sight along with it.
                let child = places.get(index + 1).map_or(0.0, |child| child.1);
                (
                    left,
                    if wide + child <= width {
                        wide + child
                    } else {
                        wide
                    },
                )
            };
            let count = places.len();
            let reveal = window.use_keyed_state(("miller-reveal", pane.0), cx, |_, _| {
                ColumnReveal::new(offset, now)
            });
            let (to, moving) = reveal.update(cx, |reveal, _| {
                reveal.sample(focused, count, strip_w, column, width, offset, instant, now)
            });
            if (to - offset).abs() > 0.01 {
                strip.set_offset(point(px(-to), px(0.0)));
            }
            if moving {
                window.request_animation_frame();
            }
        }

        let origin = bounds.origin + point(strip.offset().x, px(0.0));
        let clock = cx.background_executor().now();
        let mut columns = Vec::with_capacity(places.len());
        let mut bars = Vec::new();
        for (index, (left, wide, count)) in places.into_iter().enumerate() {
            let handle = self.miller_scroll_handles.entry((pane, index));
            let scroll = handle.or_default().clone();
            self.configure_file_scroll(&scroll);
            let base = scroll.0.borrow().base_handle.clone();
            base.set_line_scroll_height(px(row_h));
            let content_h = top + count as f32 * row_h + kit::LIST_BOTTOM * zoom;
            let frame = Bounds::new(
                origin + point(px(left), px(0.0)),
                size(px(wide), bounds.size.height),
            );
            if base.update_scroll_geometry(frame, size(px(wide), px(content_h)), clock) {
                window.request_animation_frame();
            }
            let max = self.file_scroll_max(content_h, height);
            apply_deferred(&scroll, true, height, max, |row| {
                (row < count).then(|| (top + row as f32 * row_h, row_h))
            });
            if max > 0.0 {
                // Beside the handle of the column's edge, not over it.
                let bar = div().id(("miller-bar", index)).absolute().top_0().h_full();
                let bar = bar.left(px(left)).w(px(wide - GRIP * zoom));
                bars.push(bar.vertical_scrollbar(&base));
            }
            columns.push((left, wide, base));
        }

        let view = cx.entity();
        let rename = self.renaming(pane).and_then(|(path, input)| {
            let tab = self.state.tab_states.get(&pane)?;
            let mut shown = tab.miller.columns.iter().enumerate();
            let (index, row, folder) = shown.find_map(|(index, column)| {
                let visible = tab.miller_visible_indices(index);
                let mut files = visible.iter().map(|entry| column.entries.get(*entry));
                let row = files.position(|file| file.is_some_and(|file| file.is_at(&path)))?;
                let file = column.entries.get(*visible.get(row)?)?;
                Some((index, row, matches!(file.kind(), FileKind::Dir)))
            })?;
            let (left, wide, scroll) = columns.get(index)?;
            let line = Bounds::new(
                point(px(0.0), px(top + row as f32 * row_h) + scroll.offset().y),
                size(px(*wide), px(row_h)),
            );
            let (icon_x, right) = label(line, folder, zoom);
            let name = row::name_bounds(line, icon_x, right, zoom);
            let field = row::rename_field(&input, &view, name, zoom, window, cx);
            // The field scrolls out of sight with its row.
            let column = div().absolute().left(px(*left)).top_0().w(px(*wide));
            Some(column.h_full().overflow_hidden().child(field))
        });
        let tooltip = self
            .miller_hover
            .filter(|(owner, _)| *owner == pane && self.ctx_menu.is_none())
            .and_then(|(_, (column, entry))| {
                let tab = self.state.tab_states.get(&pane)?;
                let file = tab.miller.columns.get(column)?.entries.get(entry)?;
                let told = row::Told::default();
                row::tooltip("miller", pane, column << 24 | entry, file, told)
            });

        let ink = kit::ink(cx);
        let miller = MillerCanvas {
            pane,
            app: view.downgrade(),
            columns,
            resizing: resizing.clone(),
            selection: self.selection_colors(
                pane,
                ink.accent,
                cx.theme().accent_foreground,
                ink.fg,
                ink.muted,
            ),
            zoom,
            font: window.text_style().font(),
        };
        let canvas = gpui::canvas(
            move |bounds, window, cx| (miller.prepaint(bounds, window, cx), miller),
            |bounds, (painted, miller), window, cx| {
                if let Some(painted) = painted {
                    miller.paint(bounds, &painted.columns, window, cx);
                    miller.listen(painted, window, cx);
                }
            },
        );
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id(("miller-scroll", pane.0))
                    .size_full()
                    .overflow_x_scroll()
                    .track_scroll(&strip)
                    .child(
                        div()
                            .w(px(strip_w))
                            .min_w_full()
                            .h_full()
                            .relative()
                            .child(canvas.absolute().size_full())
                            .child(miller_drag_layer(&view, pane, resizing))
                            .children(bars)
                            .children(rename),
                    ),
            )
            .children(tooltip)
            .horizontal_scrollbar(&strip)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stops_before_the_chevron_and_the_edge() {
        let row = Bounds::new(point(px(480.0), px(6.0)), size(px(240.0), px(26.0)));
        let name = |folder: bool| {
            let (icon_x, right) = label(row, folder, 1.0);
            row::name_bounds(row, icon_x, right, 1.0)
        };
        assert_eq!(name(true).left(), px(521.0));
        assert_eq!(name(false).left(), name(true).left());
        let caret = row.right() - px(CARET_X + CARET * 0.5);
        assert!(name(true).right() <= caret);
        assert_eq!(name(false).right(), px(702.0));
        // The narrowest column still shows a few letters.
        let row = Bounds::new(row.origin, size(px(COL_MIN), row.size.height));
        let (icon_x, right) = label(row, true, 1.0);
        assert!(row::name_bounds(row, icon_x, right, 1.0).size.width > px(40.0));
    }
}
