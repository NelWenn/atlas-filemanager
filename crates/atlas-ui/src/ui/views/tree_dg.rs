//! Tree view: folders open in place, with their date and size in two columns on the right.
//!
//! One element paints the rows on screen. Opening a folder turns its chevron, and its content
//! slides out from under it like a drawer, which pushes the rows below.

use super::row::{self, FileRow, RowInk};
use crate::app::App;
use crate::input::action::Action;
use crate::ui::dg::motion::{presentation_epoch, DisclosureMotion, PresenceMotion, RowMotion};
use crate::ui::dg::scroll::{apply_deferred, live_span};
use crate::ui::icons::AtlasIcon;
use crate::ui::kit;
use crate::ui::root::ctrl_scroll;
use crate::ui::surface::{line_width, paint_svg_turned, shape_text_truncated, tabular};
use crate::ui::views::details::{entry_display_date, entry_display_size, CELL_TEXT, ROW_INSET};
use atlas_model::file_entry::{FileEntry, FileKind};
use atlas_model::pane::TabId;
use atlas_model::settings::ViewMode;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, point, px, size, AnyElement, App as GpuiApp, Bounds, ContentMask, Context, DispatchPhase,
    Div, Entity, Font, Hitbox, HitboxBehavior, Hsla, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Stateful, TextAlign, WeakEntity, Window,
};
use gpui_component::scroll::ScrollableElement;
use gpui_component::ActiveTheme;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

/// The tree at zoom 1.
pub(crate) const TREE_ROW_H: f32 = 28.0;
/// Air over the first row.
pub(crate) const TREE_TOP: f32 = 6.0;
const INDENT: f32 = 18.0;
/// The room of a chevron, and the chevron itself.
const CARET_SLOT: f32 = 18.0;
const CARET: f32 = 12.0;
const DATE_W: f32 = 150.0;
const SIZE_W: f32 = 80.0;
const COLUMN_GAP: f32 = 20.0;
const NAME_END: f32 = 18.0;
/// Deep folders stop moving right while a name still has this much room.
const NAME_MIN: f32 = 100.0;
/// Narrower panes give up the date, then the size.
const DATE_FROM: f32 = 540.0;
const SIZE_FROM: f32 = 360.0;

/// File, depth, whether it is open, whether it can be.
type Rows = Arc<[(FileEntry, usize, bool, bool)]>;

#[derive(Clone, Copy)]
struct TreeLayout {
    zoom: f32,
    name_right: f32,
    date_left: f32,
    /// Sizes line up on their last digit.
    size_right: f32,
    /// How visible the date and the size are.
    shown: (f32, f32),
}

impl TreeLayout {
    fn new(width: f32, zoom: f32, shown: (f32, f32)) -> Self {
        let gap = COLUMN_GAP * zoom;
        let size_right = width - gap;
        let size_left = size_right - SIZE_W * zoom;
        let date_left = size_left - gap - DATE_W * zoom;
        let name_right = if shown.0 > 0.01 {
            date_left - gap
        } else if shown.1 > 0.01 {
            size_left - gap
        } else {
            width - NAME_END * zoom
        };
        Self {
            zoom,
            name_right,
            date_left,
            size_right,
            shown,
        }
    }

    /// Where the chevron of a row starts.
    fn indent(&self, depth: usize) -> f32 {
        let start = ROW_INSET * self.zoom;
        let last = self.name_right - (CARET_SLOT + row::NAME_X + NAME_MIN) * self.zoom;
        (start + depth as f32 * INDENT * self.zoom).min(last.max(start))
    }

    fn icon_x(&self, depth: usize) -> f32 {
        self.indent(depth) + CARET_SLOT * self.zoom
    }
}

struct TreeCanvas {
    pane: TabId,
    app: WeakEntity<App>,
    rows: Rows,
    scroll: gpui::ScrollHandle,
    layout: TreeLayout,
    row_h: f32,
    top: f32,
    selection: (Hsla, Hsla),
    font: Font,
}

#[derive(Clone)]
struct TreeRow {
    row: usize,
    depth: usize,
    /// Place in the scrolled content, motion included.
    y: f32,
    /// A row sliding out from under its folder only shows below this.
    clip: Option<f32>,
    /// How far the chevron has turned, for a folder that can open.
    openness: Option<f32>,
    date: SharedString,
    size: SharedString,
    file: FileRow,
}

/// Rows as they are on screen, for the pointer.
type Hits = Rc<[(usize, Bounds<Pixels>)]>;

impl TreeCanvas {
    fn collect(&self, span: std::ops::Range<usize>, app: &App) -> Vec<TreeRow> {
        let Some(tab) = app.state.tab_states.get(&self.pane) else {
            return Vec::new();
        };
        let selected = |row: usize| tab.selection.selected.contains(&row);
        span.filter_map(|row| {
            let (file, depth, open, can_open) = self.rows.get(row)?;
            Some(TreeRow {
                row,
                depth: *depth,
                y: self.top + row as f32 * self.row_h,
                clip: None,
                openness: can_open.then_some(f32::from(u8::from(*open))),
                date: entry_display_date(file).into(),
                size: entry_display_size(file).into(),
                file: FileRow {
                    selected: selected(row),
                    cursor: tab.selection.keyboard_cursor == Some(row),
                    hovered: app.details_hover == Some((self.pane, row)),
                    joins: (row > 0 && selected(row - 1), selected(row + 1)),
                    ..FileRow::new(file, self.pane, app)
                },
            })
        })
        .collect()
    }

    fn line(&self, y: f32, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            bounds.origin + point(px(0.0), px(y)),
            size(bounds.size.width, px(self.row_h)),
        )
    }

    fn prepaint(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> Option<(Hitbox, Vec<TreeRow>, Hits)> {
        let _perf = crate::perf::span("tree_dg.prepaint");
        crate::perf::count("tree_dg.prepaint");
        let app_entity = self.app.upgrade()?;
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let (pane, row_h) = (self.pane, self.row_h);
        // Smooth scrolling moves on after render: only the offset of this very pass
        // tells which rows are on screen.
        let viewport = self.scroll.bounds();
        let scroll_y = (-f32::from(self.scroll.offset().y)).max(0.0);
        let height = f32::from(viewport.size.height);
        let from = scroll_y - self.top;
        let (start, end) = live_span(from, from + height, row_h, 2, self.rows.len());

        let now = Instant::now();
        let (mut rows, epoch, instant) = {
            let app = app_entity.read(cx);
            let (epoch, instant) = row::settle(app, pane, cx);
            (self.collect(start..end, app), epoch, instant)
        };
        let motion = window.use_keyed_state(("tree-motion", pane.0), cx, |_, _| {
            RowMotion::<PathBuf>::new(epoch, [0.0; 3])
        });
        let targets: Vec<_> = rows
            .iter()
            .map(|row| (row.file.path.clone(), row.row, row.y))
            .collect();
        let (places, moving) = motion.update(cx, |motion, _| {
            // However long the opened folder is, the rows it pushes away really travel.
            motion.long_journey_rows = (height / row_h).ceil() + 2.0;
            motion.sample(&targets, epoch, [scroll_y, row_h, height], instant, now)
        });

        let folders: Vec<_> = rows
            .iter()
            .filter_map(|row| Some((row.file.path.clone(), row.openness? > 0.0)))
            .collect();
        let disclosure = window.use_keyed_state(("tree-disclosure", pane.0), cx, |_, _| {
            DisclosureMotion::<PathBuf>::new()
        });
        let (turned, turning) =
            disclosure.update(cx, |state, _| state.sample(&folders, instant, now));
        let openings = rows.iter_mut().filter_map(|row| row.openness.as_mut());
        for (openness, turned) in openings.zip(turned) {
            *openness = turned;
        }

        let presence = window.use_keyed_state(("tree-presence", pane.0), cx, |_, _| {
            PresenceMotion::<PathBuf, TreeRow>::new()
        });
        let resting: Vec<_> = rows
            .into_iter()
            .map(|row| (row.file.path.clone(), row))
            .collect();
        let width = f32::from(bounds.size.width);
        let epoch = presentation_epoch(epoch, &[scroll_y, height, row_h, width]);
        let (samples, fading) =
            presence.update(cx, |state, _| state.sample(resting, epoch, instant, now));
        let mut rows: Vec<_> = samples
            .into_iter()
            .map(|sample| {
                let mut row = sample.value;
                row.file.present(sample.opacity, sample.interactive);
                row
            })
            .collect();
        if moving {
            // The rows still listed come last, in the order they were given.
            let live = rows.iter_mut().filter(|row| row.file.interactive);
            for (row, (_, y, _)) in live.zip(places) {
                row.y = y;
                row.file.joins = (false, false);
            }
        }
        if fading {
            let slides: Vec<_> = rows
                .iter()
                .map(|row| {
                    let slot = self.top + row.row as f32 * row_h;
                    let file = &row.file;
                    (
                        file.path.as_path(),
                        slot,
                        row.y,
                        file.opacity,
                        file.interactive,
                    )
                })
                .collect();
            let places = drawers(&slides, row_h);
            for (row, (y, clip, opacity)) in rows.iter_mut().zip(places) {
                (row.y, row.clip, row.file.opacity) = (y, clip, opacity);
            }
        }
        if moving || turning || fading {
            window.request_animation_frame();
        }

        let on_screen = viewport.intersect(&window.content_mask().bounds);
        let has_drag = cx.has_active_drag();
        let live = || rows.iter().filter(|row| row.file.interactive);
        let hits: Hits = live()
            .map(|row| (row.row, self.line(row.y, bounds)))
            .collect();
        app_entity.update(cx, |app, cx| {
            let folders = live().zip(hits.iter()).filter(|(row, _)| row.file.folder);
            let folders =
                folders.map(|(row, (_, line))| (row.file.path.clone(), line.intersect(&on_screen)));
            row::register_folders(app, pane, has_drag, folders);
            app.row_rects.borrow_mut().insert(pane, hits.to_vec());
            app.pane_view_bounds.insert(pane, viewport);
            app.refresh_rubber_for_pane(pane, cx);
            // Icons resolve off thread: ask for them a screenful before they show.
            let ahead = (end - start).max(2);
            let near = start.saturating_sub(ahead)..(end + ahead).min(self.rows.len());
            for (file, ..) in &self.rows[near] {
                app.maybe_request_file_icon(&row::icon_ref(file));
            }
        });
        Some((hitbox, rows, hits))
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        rows: &[TreeRow],
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let _perf = crate::perf::span("tree_dg.paint");
        crate::perf::count("tree_dg.paint");
        let layout = &self.layout;
        let digits = tabular(&self.font);
        let with = RowInk {
            app: &self.app,
            ink: kit::ink(cx),
            font: &self.font,
            selection: self.selection,
            zoom: layout.zoom,
        };
        let inset = px(ROW_INSET * layout.zoom);
        for row in rows {
            let line = self.line(row.y, bounds);
            let clip = row.clip.map(|top| ContentMask {
                bounds: Bounds::from_corners(
                    bounds.origin + point(px(0.0), px(top)),
                    bounds.bottom_right(),
                ),
                fade_out: Default::default(),
            });
            let pill = Bounds::new(
                line.origin + point(inset, px(0.0)),
                size(
                    (line.size.width - inset * 2.0).max(px(0.0)),
                    line.size.height,
                ),
            );
            let label = (
                line.left() + px(layout.icon_x(row.depth)),
                line.left() + px(layout.name_right),
            );
            window.with_content_mask(clip, |window| {
                self.paint_guides(row, line, with.ink.hairline, window);
                row.file
                    .paint(&with, pill, label, window, cx, |muted, window, cx| {
                        self.paint_columns(row, line, muted, &digits, window, cx);
                    });
            });
        }
    }

    /// A line under the chevron of each folder the row is in.
    fn paint_guides(&self, row: &TreeRow, line: Bounds<Pixels>, color: Hsla, window: &mut Window) {
        let layout = &self.layout;
        window.with_element_opacity(Some(row.file.opacity), |window| {
            for level in 0..row.depth {
                let x = layout.indent(level);
                if x >= layout.indent(row.depth) {
                    break;
                }
                let x = (x + CARET_SLOT * 0.5 * layout.zoom).round();
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        line.origin + point(px(x), px(0.0)),
                        size(px(1.0), line.size.height),
                    ),
                    color,
                ));
            }
        });
    }

    fn paint_columns(
        &self,
        row: &TreeRow,
        line: Bounds<Pixels>,
        muted: Hsla,
        digits: &Font,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let layout = &self.layout;
        let z = layout.zoom;
        if let Some(openness) = row.openness {
            let center = point(
                line.left() + px(layout.indent(row.depth) + CARET_SLOT * 0.5 * z),
                line.center().y,
            );
            let caret = Bounds::centered_at(center, size(px(CARET * z), px(CARET * z)));
            let glyph = AtlasIcon::CaretRight.path();
            paint_svg_turned(window, cx, caret, glyph, muted, openness * 0.25);
        }
        for (text, room, shown, ends) in [
            (&row.date, DATE_W, layout.shown.0, false),
            (&row.size, SIZE_W, layout.shown.1, true),
        ] {
            if shown <= 0.01 || text.is_empty() {
                continue;
            }
            let (text_size, ink) = (px(CELL_TEXT * z), muted.opacity(shown));
            let text = shape_text_truncated(text, digits, text_size, ink, room * z, window);
            let x = if ends {
                layout.size_right - line_width(&text)
            } else {
                layout.date_left
            };
            let at = line.origin + point(px(x), px(0.0));
            let _ = text.paint(at, line.size.height, TextAlign::Left, None, window, cx);
        }
    }

    /// One set of listeners for the whole tree. `hits` comes along because the app forgets
    /// its own copy whenever it renders without this pane.
    fn listen(&self, hitbox: Hitbox, hits: Hits, window: &mut Window, cx: &mut GpuiApp) {
        let pane = self.pane;
        let viewport = self.scroll.bounds();
        let row_at = move |at: Point<Pixels>| {
            if !viewport.contains(&at) {
                return None;
            }
            hits.iter()
                .find(|(_, line)| line.contains(&at))
                .map(|(row, _)| *row)
        };
        let hover = row_at.clone();
        row::follow_pointer(
            self.app.clone(),
            pane,
            hitbox.clone(),
            hitbox.origin,
            |app| &mut app.details_hover,
            move |_, at| hover(at),
            window,
            cx,
        );

        let app = self.app.clone();
        let rows = self.rows.clone();
        let (layout, left) = (self.layout, viewport.left());
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let hit = row_at(ev.position);
            let handled = app.update(cx, |app, cx| {
                // The marquee starts from it, even on empty ground.
                app.pane_view_bounds.insert(pane, viewport);
                let Some((row, (file, depth, _, can_open))) =
                    hit.and_then(|row| Some((row, rows.get(row)?)))
                else {
                    return false;
                };
                let path = file.path();
                match ev.button {
                    MouseButton::Left => {
                        let caret = px(layout.indent(*depth));
                        let caret = caret..caret + px(CARET_SLOT * layout.zoom);
                        if *can_open && caret.contains(&(ev.position.x - left)) {
                            let clicks = ev.click_count;
                            if !app.suppress_navigation_double_click(pane, ev.position, clicks) {
                                app.activate_tab(pane);
                                app.process_actions([Action::ToggleTreeExpand(path)]);
                                app.notify_pane(pane, cx);
                                cx.notify();
                            }
                        } else {
                            app.tree_entry_left_mouse_down(
                                pane,
                                row,
                                path,
                                matches!(file.kind(), FileKind::Dir),
                                ev.position,
                                ev.modifiers.shift,
                                ev.modifiers.control || ev.modifiers.platform,
                                ev.click_count,
                                cx,
                            );
                        }
                    }
                    MouseButton::Right => app.tree_menu(pane, row, ev.position, window, cx),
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

/// A row as the drawers see it: path, slot, place, opacity, and whether it is still listed.
type Slide<'a> = (&'a Path, f32, f32, f32, bool);

/// Opening or closing a folder moves a drawer: its content slides out from below its row, or
/// back there, and the rest of the list stays glued to it. The rows that were on screen before
/// already do, with the spring of these opacities: this places the ones that come and go.
/// Gives back the place of each row, the line above which it is hidden, and its opacity.
fn drawers(rows: &[Slide], row_h: f32) -> Vec<(f32, Option<f32>, f32)> {
    let stays = |&(.., opacity, listed): &Slide| listed && opacity >= 1.0;
    let staying = rows.iter().enumerate().filter(|(_, row)| stays(row));
    let staying: HashMap<&Path, usize> = staying.map(|(ix, row)| (row.0, ix)).collect();
    let folder = |path: &Path| {
        let mut folders = path.ancestors().skip(1);
        folders.find_map(|folder| staying.get(folder).copied())
    };

    // For what each folder shows and hides: its first and last slots, and how far out it is.
    let mut contents: BTreeMap<(usize, bool), (f32, f32, f32)> = BTreeMap::new();
    for &(path, slot, _, opacity, listed) in rows.iter().filter(|row| !stays(row)) {
        if let Some(ix) = folder(path) {
            let all = contents
                .entry((ix, listed))
                .or_insert((slot, slot, opacity));
            *all = (all.0.min(slot), all.1.max(slot), all.2.max(opacity));
        }
    }
    // Further from their folder, rows only come into sight or leave it.
    contents.retain(|(ix, _), (first, ..)| (*first - rows[*ix].1 - row_h).abs() < 0.5);

    let place = |row: &Slide| {
        let &(path, slot, y, opacity, listed) = row;
        if stays(row) {
            return (y, None, opacity);
        }
        let own = folder(path).and_then(|ix| Some((ix, contents.get(&(ix, listed))?)));
        if let Some((ix, (first, last, out))) = own {
            let edge = rows[ix].2 + row_h;
            let hidden = (last - first + row_h) * (1.0 - out);
            return (
                edge + slot - first - hidden,
                Some(edge),
                0.4 + 0.6 * opacity,
            );
        }
        // What the drawer above pushes out of sight, or lets back in.
        let mut above = contents
            .iter()
            .filter(|((ix, shows), _)| *shows != listed && rows[*ix].1 < slot);
        above
            .next_back()
            .map_or((y, None, opacity), |((ix, _), (first, last, out))| {
                let moved = rows[*ix].2 - rows[*ix].1;
                (slot + moved + (last - first + row_h) * out, None, 1.0)
            })
    };
    rows.iter().map(place).collect()
}

/// Transparent drag source over the rows. The press already selected the row, so a drag
/// carries the whole selection of the tree.
fn tree_drag_layer(view: &Entity<App>, pane: TabId, row_h: f32) -> Stateful<Div> {
    let drag_view = view.clone();
    div()
        .id(("tree-drag-layer", pane.0))
        .absolute()
        .on_drag_alt(move |cursor_offset, cursor_style, window, cx| {
            let item = {
                let app = drag_view.read(&*cx);
                let row = (f32::from(cursor_offset.y) / row_h.max(1.0)).floor() as usize;
                app.state.tab_states.get(&pane).and_then(|ts| {
                    if !ts.selection.selected.contains(&row) {
                        return None;
                    }
                    ts.visible_tree_rows_snapshot()
                        .get(row)
                        .map(|r| (row, r.0.path()))
                })
            };
            let Some((row, anchor)) = item else {
                return crate::ui::drag::empty_any_drag(cx);
            };
            crate::ui::drag::build_file_any_drag(
                &drag_view,
                Some((pane, row)),
                anchor,
                cursor_style,
                window,
                cx,
            )
        })
}

impl App {
    /// The menu of a row acts on the whole selection when the row is part of it.
    fn tree_menu(
        &mut self,
        pane: TabId,
        row: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_tab(pane);
        let Some(tab) = self.state.tab_states.get_mut(&pane) else {
            return;
        };
        if tab.selection.selected.contains(&row) {
            tab.selection.keyboard_cursor = Some(row);
        } else {
            tab.selection.select(row, &[row], false, false);
        }
        let selected = tab.selected_entries(&ViewMode::Tree);
        let paths = selected.into_iter().map(|file| file.path()).collect();
        self.open_ctx_menu(paths, at, window, cx);
        self.notify_pane(pane, cx);
        cx.notify();
    }

    /// Count and known bytes of the selected rows, from the tree as it was last laid out.
    pub(crate) fn tree_selection_totals(&self, pane: TabId) -> Option<(usize, u64)> {
        let state = self.state.tab_states.get(&pane)?;
        let (fingerprint, rows, _) = self.tree_rows_cache.get(&pane)?;
        let chosen = &state.selection.selected;
        if chosen.is_empty() || *fingerprint != tree_fingerprint(state) {
            return None;
        }
        let sizes = chosen.iter().filter_map(|row| rows.get(*row));
        let sizes = sizes.map(|(entry, ..)| entry.size().unwrap_or(0));
        Some(sizes.fold((0, 0), |(count, bytes), size| (count + 1, bytes + size)))
    }

    pub(crate) fn render_tree_view_dg(
        &mut self,
        pane_id: TabId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::perf::count("render.view.tree_dg");
        // Scrolling re-renders the pane every frame: rebuilding (and cloning) the whole
        // flattened tree each time made long listings stutter, so reuse it until the
        // listing / expansion / filter fingerprint changes.
        let fingerprint = {
            let Some(ts) = self.state.tab_states.get(&pane_id) else {
                return div().into_any_element();
            };
            tree_fingerprint(ts)
        };
        let cached = self
            .tree_rows_cache
            .get(&pane_id)
            .filter(|(fp, _, _)| *fp == fingerprint)
            .map(|(_, _, pending)| pending.clone());
        let pending: Vec<PathBuf> = match cached {
            Some(hit) => hit,
            None => {
                let Some(ts) = self.state.tab_states.get_mut(&pane_id) else {
                    return div().into_any_element();
                };
                let rows: Rows = ts
                    .visible_tree_rows()
                    .into_iter()
                    .map(|(e, d, exp, has)| (e.clone(), d, exp, has))
                    .collect::<Vec<_>>()
                    .into();
                let pending: Vec<PathBuf> = rows
                    .iter()
                    .filter(|(entry, _, expanded, _)| entry.kind() == FileKind::Dir && *expanded)
                    .map(|(entry, ..)| entry.path())
                    .collect();
                self.tree_rows_cache
                    .insert(pane_id, (fingerprint, rows, pending.clone()));
                pending
            }
        };

        // Fetch children asynchronously if an expanded directory has not loaded them yet.
        for path in pending {
            let has_children = self
                .state
                .tab_states
                .get(&pane_id)
                .is_some_and(|ts| ts.tree.children.contains_key(&path));
            if !has_children {
                self.spawn_list_tree(pane_id, path);
            }
        }
        self.view_frame(pane_id, Self::tree_body, cx)
    }

    fn tree_body(
        &mut self,
        pane: TabId,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = self.tree_rows_cache.get(&pane).map(|(_, rows, _)| rows);
        let Some(rows) = rows.filter(|rows| !rows.is_empty()).cloned() else {
            return div()
                .size_full()
                .children(self.empty_state(pane, cx))
                .into_any_element();
        };
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let (row_h, top) = (TREE_ROW_H * zoom, TREE_TOP * zoom);
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let still = cx.reduce_motion();
        let [date, size_] =
            [("tree-date", DATE_FROM), ("tree-size", SIZE_FROM)].map(|(key, from)| {
                let target = f32::from(u8::from(width >= from * zoom));
                kit::glide((key, pane.0), target, kit::GLIDE, still, window, cx)
            });
        let layout = TreeLayout::new(width, zoom, (date, size_));

        let view = cx.entity();
        let ink = kit::ink(cx);
        let content_h = top + rows.len() as f32 * row_h + kit::LIST_BOTTOM * zoom;
        let scroll = self.scroll_handle_for(pane);
        let base = scroll.0.borrow().base_handle.clone();
        base.set_line_scroll_height(px(row_h));
        let max = self.file_scroll_max(content_h, height);
        apply_deferred(&scroll, true, height, max, |row| {
            (row < rows.len()).then(|| (top + row as f32 * row_h, row_h))
        });

        let rename = self.renaming(pane).and_then(|(path, input)| {
            let (row, (_, depth, ..)) = rows
                .iter()
                .enumerate()
                .find(|(_, (file, ..))| file.is_at(&path))?;
            let line = Bounds::new(
                point(px(0.0), px(top + row as f32 * row_h)),
                size(px(width), px(row_h)),
            );
            let icon_x = px(layout.icon_x(*depth));
            let name = row::name_bounds(line, icon_x, px(layout.name_right), zoom);
            Some(row::rename_field(&input, &view, name, zoom, window, cx))
        });
        let tooltip = self
            .details_hover
            .filter(|(owner, _)| *owner == pane && self.ctx_menu.is_none())
            .and_then(|(_, row)| {
                let (file, depth, ..) = rows.get(row)?;
                let room = layout.name_right - layout.icon_x(*depth) - row::NAME_X * zoom;
                let told = row::Told {
                    name: row::name_fits(file, room, zoom, window),
                    size: layout.shown.1 > 0.01,
                    modified: layout.shown.0 > 0.01,
                };
                row::tooltip("tree", pane, row, file, told)
            });

        let count = rows.len();
        let tree = TreeCanvas {
            pane,
            app: view.downgrade(),
            rows,
            scroll: base.clone(),
            layout,
            row_h,
            top,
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
            move |bounds, window, cx| (tree.prepaint(bounds, window, cx), tree),
            |bounds, (painted, tree), window, cx| {
                if let Some((hitbox, rows, hits)) = painted {
                    tree.paint(bounds, &rows, window, cx);
                    tree.listen(hitbox, hits, window, cx);
                }
            },
        );
        let drag_layer = tree_drag_layer(&view, pane, row_h)
            .top(px(top))
            .w_full()
            .h(px(count as f32 * row_h));
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id(("tree-scroll", pane.0))
                    .size_full()
                    .overflow_y_scroll()
                    .overflow_fade(kit::soft_top(&base))
                    .track_scroll(&base)
                    .on_scroll_wheel(move |ev, window, cx| {
                        ctrl_scroll(ev, pane, &view, window, cx);
                    })
                    .child(
                        div()
                            .w_full()
                            .h(px(content_h))
                            .min_h_full()
                            .relative()
                            .child(canvas.absolute().size_full())
                            .child(drag_layer)
                            .children(rename),
                    ),
            )
            .children(tooltip)
            .vertical_scrollbar(&base)
            .into_any_element()
    }
}

/// Cheap, order-independent digest of everything `visible_tree_rows` reads: the
/// root listing, filter/visibility flags, which folders are expanded and the
/// identity (pointer + length) of each loaded child list.
fn tree_fingerprint(ts: &atlas_model::tab::TabState) -> u64 {
    use std::hash::{Hash, Hasher};
    let hash_one = |value: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value(&mut hasher);
        hasher.finish()
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ts.entries_version.hash(&mut hasher);
    ts.filter.hash(&mut hasher);
    ts.show_files.hash(&mut hasher);
    ts.show_folders.hash(&mut hasher);
    ts.tree.expanded.len().hash(&mut hasher);
    ts.tree.children.len().hash(&mut hasher);
    let expanded = ts
        .tree
        .expanded
        .iter()
        .fold(0_u64, |acc, path| acc ^ hash_one(&|h| path.hash(h)));
    let children = ts.tree.children.iter().fold(0_u64, |acc, (path, list)| {
        acc ^ hash_one(&|h| {
            path.hash(h);
            (list.as_ptr() as usize).hash(h);
            list.len().hash(h);
        })
    });
    expanded.hash(&mut hasher);
    children.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_leave_the_name_its_room() {
        let edges = |width: f32, shown: (f32, f32)| TreeLayout::new(width, 1.0, shown).name_right;
        let both = TreeLayout::new(700.0, 1.0, (1.0, 1.0));
        assert_eq!((both.size_right, both.date_left), (680.0, 430.0));
        assert_eq!(both.name_right, 410.0);
        assert_eq!(edges(700.0, (0.0, 1.0)), 580.0);
        assert_eq!(edges(700.0, (0.0, 0.0)), 682.0);
        // A folder moves right by one step per level, until its name would not fit any more.
        assert_eq!(both.indent(2) - both.indent(1), INDENT);
        assert_eq!(both.indent(40), both.indent(41));
        assert!(both.name_right - both.icon_x(40) - row::NAME_X >= NAME_MIN);
    }

    #[test]
    fn a_folder_opens_like_a_drawer() {
        let slide = |rows: &[(&'static str, f32, f32, f32, bool)]| {
            let rows: Vec<Slide> = rows
                .iter()
                .map(|&(path, slot, y, opacity, listed)| {
                    (Path::new(path), slot, y, opacity, listed)
                })
                .collect();
            let placed = drawers(&rows, 24.0).into_iter();
            placed.map(|(y, clip, _)| (y, clip)).collect::<Vec<_>>()
        };
        // A quarter open: each row follows the one above, the last ones off the screen too.
        let opening = slide(&[
            ("C:/pushed", 48.0, 48.0, 0.75, false),
            ("C:/parent", 0.0, 0.0, 1.0, true),
            ("C:/parent/child", 24.0, 27.0, 0.25, true),
            ("C:/parent/child/deep", 48.0, 51.0, 0.25, true),
            ("C:/next", 72.0, 36.0, 1.0, true),
        ]);
        let under = Some(24.0);
        let (pushed, parent, next) = ((60.0, None), (0.0, None), (36.0, None));
        let expected = [pushed, parent, (-12.0, under), (12.0, under), next];
        assert_eq!(opening, expected);
        // Nearly closed, the next rows come up with it.
        let closing = slide(&[
            ("C:/parent/child", 24.0, 24.0, 0.25, false),
            ("C:/parent", 0.0, 0.0, 1.0, true),
            ("C:/next", 24.0, 30.0, 1.0, true),
            ("C:/pulled", 48.0, 51.0, 0.75, true),
        ]);
        let expected = [(6.0, under), (0.0, None), (30.0, None), (54.0, None)];
        assert_eq!(closing, expected);
        // A row of an open folder that merely comes into sight does not travel from there.
        let scrolled = slide(&[
            ("C:/parent", 0.0, 0.0, 1.0, true),
            ("C:/parent/far", 120.0, 123.0, 0.5, true),
        ]);
        assert_eq!(scrolled, [(0.0, None), (123.0, None)]);
    }
}
