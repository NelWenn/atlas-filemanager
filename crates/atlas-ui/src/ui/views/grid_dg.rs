//! Icon view: every file is a card, a quiet tile holding its art above its name.
//!
//! The whole grid is one element. Cards are placed by arithmetic (`GridLayout`), only
//! the rows on screen are built, and `GridHitModel` answers every pointer question
//! with the rectangles that were really painted.

use crate::app::{App, GridHitModel};
use crate::ui::dg::motion::{
    DisclosureMotion, GridItemBounds, GridMotion, PresenceMotion, ResourceFade,
};
use crate::ui::drag::FileDragSource as _;
use crate::ui::drag_hover::{
    DragHoverCommand, DragHoverDropCommand, DragHoverId, DragHoverKind, DragHoverTarget,
};
use crate::ui::file_icons::FileIcon;
use crate::ui::group_header::GROUP_BAND_H;
use crate::ui::icons::AtlasIcon;
use crate::ui::kit::{self, Ink};
use crate::ui::layout_region::{layout_region, timed_layout_region, PANE_VIEWPORT_TIMINGS};
use crate::ui::root::{ctrl_scroll, pane_bounds_recorder, zone_recorder};
use crate::ui::selection_checkbox::{self, CheckState};
use crate::ui::surface::{line_width, paint_rounded, paint_svg_icon, shape_text, wrap_name};
use atlas_model::file_entry::FileKind;
use atlas_model::pane::TabId;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, point, px, size, AnyElement, App as GpuiApp, Bounds, Context, Corners, DispatchPhase,
    Element, ElementId, Font, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, Pixels, ShapedLine,
    SharedString, Style, TextAlign, WeakEntity, Window,
};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{v_flex, ActiveTheme, ElementExt};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// Air between a card's edge and its tile. It only shows while the card is raised.
const CARD_PAD: f32 = 6.0;
const TILE_RADIUS: f32 = 9.0;
/// Tiles are a little wider than tall, like the art they hold.
const TILE_RATIO: f32 = 0.78;
/// With `CARD_PAD`, tiles line up with the folder's title above them.
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 4.0;
const NAME_GAP: f32 = 7.0;
/// Every card has room for a name on two lines.
const NAME_LINE: f32 = 17.0;
const NAME_LINES: usize = 2;
const META_H: f32 = 16.0;
const NAME_TEXT: f32 = 13.0;
const META_TEXT: f32 = 11.0;
/// Smaller cards only show their name.
const META_MIN: f32 = 104.0;
const CHECK: f32 = 16.0;
const CHECK_INSET: f32 = 8.0;
/// Tiles lower than this have no room for a checkbox beside their art.
const CHECK_MIN_TILE: f32 = 56.0;

/// Height under the tile: gap, name, details, margin.
fn label_height(thumb: f32, lines: usize) -> f32 {
    let meta = if thumb >= META_MIN { META_H } else { 0.0 };
    NAME_GAP + lines as f32 * NAME_LINE + meta + CARD_PAD
}

/// Geometry of the grid in real pixels, shared by painting, marquee hits and
/// keyboard scrolling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GridLayout {
    pub cols: usize,
    pub cell_w: f32,
    pub cell_h: f32,
    pub gap: f32,
    pub pad_x: f32,
    pub pad_y: f32,
}

impl GridLayout {
    pub(crate) fn new(pane_w: f32, thumb: f32, spacing: f32, zoom: f32) -> Self {
        let gap = spacing.clamp(4.0, 48.0) * zoom;
        let pad_x = PAD_X * zoom;
        let inner = pane_w - 2.0 * pad_x;
        let cols = ((inner + gap) / (thumb * zoom + gap)).floor().max(1.0) as usize;
        let tile_h = (thumb - 2.0 * CARD_PAD) * TILE_RATIO;
        Self {
            cols,
            cell_w: 0.0,
            cell_h: (CARD_PAD + tile_h + label_height(thumb, NAME_LINES)) * zoom,
            gap,
            pad_x,
            pad_y: PAD_Y * zoom,
        }
        .fit(pane_w)
    }

    /// Cards share the width that is left over, so both edges of the grid stay flush.
    fn fit(mut self, pane_w: f32) -> Self {
        let inner = pane_w - 2.0 * self.pad_x + self.gap;
        self.cell_w = (inner / self.cols as f32 - self.gap).max(1.0);
        self
    }

    pub(crate) fn pitch_x(&self) -> f32 {
        self.cell_w + self.gap
    }

    /// Rows sit closer than columns: most names leave their second line empty.
    pub(crate) fn pitch_y(&self) -> f32 {
        self.cell_h + self.gap * 0.6
    }

    /// Top-left corner of a card in the scrolled content, group bands aside.
    pub(crate) fn origin(&self, pos: usize) -> (f32, f32) {
        (
            self.pad_x + (pos % self.cols) as f32 * self.pitch_x(),
            self.pad_y + (pos / self.cols) as f32 * self.pitch_y(),
        )
    }
}

/// Parts of a card whose size may still be animating.
struct CardSlots {
    /// The card itself, without the line its name leaves empty.
    card: Bounds<Pixels>,
    tile: Bounds<Pixels>,
    name: Bounds<Pixels>,
    meta: Bounds<Pixels>,
}

impl CardSlots {
    fn new(cell: Bounds<Pixels>, thumb: f32, lines: usize, zoom: f32) -> Self {
        let pad = px(CARD_PAD * zoom);
        let w = (cell.size.width - pad * 2.0).max(px(1.0));
        let tile_h = cell.size.height - pad - px(label_height(thumb, NAME_LINES) * zoom);
        let tile = Bounds::new(cell.origin + point(pad, pad), size(w, tile_h.max(px(1.0))));
        let name = Bounds::new(
            point(tile.left(), tile.bottom() + px(NAME_GAP * zoom)),
            size(w, px(lines as f32 * NAME_LINE * zoom)),
        );
        let card_h = tile.bottom() - cell.top() + px(label_height(thumb, lines) * zoom);
        Self {
            card: Bounds::new(cell.origin, size(cell.size.width, card_h)),
            tile,
            name,
            meta: Bounds::new(name.bottom_left(), size(w, px(META_H * zoom))),
        }
    }

    fn check(&self, zoom: f32) -> Option<Bounds<Pixels>> {
        (self.tile.size.height >= px(CHECK_MIN_TILE * zoom)).then(|| {
            Bounds::new(
                self.tile.origin + point(px(CHECK_INSET * zoom), px(CHECK_INSET * zoom)),
                size(px(CHECK * zoom), px(CHECK * zoom)),
            )
        })
    }
}

#[derive(Clone)]
struct Card {
    pos: usize,
    entry: usize,
    path: PathBuf,
    /// The name, already broken and coloured.
    name: Vec<ShapedLine>,
    /// What is known about it, then the same in fewer words when that is too long.
    meta: Vec<SharedString>,
    icon: FileIcon,
    /// Place in the scrolled content, motion included.
    at: GridItemBounds,
    hidden: bool,
    symlink: bool,
    selected: bool,
    cursor: bool,
    hovered: bool,
    /// Files dragged over this folder are about to open it.
    blinking: bool,
    /// Its name is under the rename field.
    unnamed: bool,
    /// 0 at rest, 1 once lifted under the pointer.
    raised: f32,
    checked_at: Option<Instant>,
    art_opacity: f32,
    opacity: f32,
    /// False while a removed card fades out.
    interactive: bool,
}

pub(crate) struct GridDgElement {
    pane: TabId,
    app: WeakEntity<App>,
    cells: Arc<Vec<usize>>,
    range: std::ops::Range<usize>,
    layout: GridLayout,
    bands: atlas_model::grouping::RowBands,
    thumb: f32,
    scroll_y: f32,
    viewport_h: f32,
    zoom: f32,
    /// Fill of the selected name and the ink on it.
    selection: (Hsla, Hsla),
    focused: bool,
    font: Font,
    /// Where the rename field lies in the content.
    field: Option<Bounds<Pixels>>,
}

impl IntoElement for GridDgElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

pub(crate) struct GridDgPrepaint {
    hitbox: Hitbox,
    cards: Vec<Card>,
}

impl GridDgElement {
    /// Cards of the rows on screen at their resting place, read from the app's state.
    fn collect(&self, layout: &GridLayout, fg: Hsla, app: &App, window: &Window) -> Vec<Card> {
        let Some(tab) = app.state.tab_states.get(&self.pane) else {
            return Vec::new();
        };
        let mut font = self.font.clone();
        font.weight = FontWeight::MEDIUM;
        let room = layout.cell_w - (2.0 * CARD_PAD + 10.0) * self.zoom;
        self.range
            .clone()
            .filter_map(|pos| {
                let entry = *self.cells.get(pos)?;
                let file = tab.entries.get(entry)?;
                let path = file.path();
                let is_dir = matches!(file.kind(), FileKind::Dir);
                let selected = tab.selection.selected.contains(&entry);
                let (x, y) = layout.origin(pos);
                let mut meta = Vec::new();
                if self.thumb >= META_MIN {
                    let items = is_dir.then(|| app.folder_items(&path)).flatten();
                    // An empty folder may still hide a file or two, which nobody asked about.
                    let size = file
                        .size()
                        .filter(|size| !is_dir || (*size > 0 && items != Some(0)))
                        .map(crate::ui::humanize::format_size);
                    let items = items.map(|items| crate::ui::humanize::count_items(items as usize));
                    if let (Some(items), Some(size)) = (&items, &size) {
                        meta.push(format!("{items} · {size}").into());
                    }
                    meta.extend(items.or(size).map(SharedString::from));
                }
                let y = y + self.bands.shift(pos / layout.cols);
                let name = wrap_name(
                    &file.shown_name(),
                    &font,
                    px(NAME_TEXT * self.zoom),
                    if selected { self.selection.1 } else { fg },
                    room,
                    window,
                );
                let unnamed = self.field.is_some_and(|field| {
                    let cell = size(px(layout.cell_w), px(layout.cell_h));
                    let cell = Bounds::new(point(px(x), px(y)), cell);
                    let slots = CardSlots::new(cell, self.thumb, name.len(), self.zoom);
                    slots.name.intersects(&field)
                });
                Some(Card {
                    pos,
                    entry,
                    name,
                    meta,
                    icon: app.file_icon_for_entry(&path, &file.kind(), file.extension().as_deref()),
                    at: GridItemBounds {
                        x,
                        y,
                        w: layout.cell_w,
                        h: layout.cell_h,
                    },
                    hidden: file.is_hidden(),
                    symlink: file.is_symlink(),
                    selected,
                    cursor: tab.selection.keyboard_cursor == Some(entry),
                    hovered: app.grid_hover == Some((self.pane, entry)),
                    blinking: is_dir
                        && app.drag_hover.blink_id.as_ref()
                            == Some(&DragHoverId::Folder(self.pane, path.clone())),
                    unnamed,
                    raised: 0.0,
                    checked_at: None,
                    art_opacity: 1.0,
                    opacity: 1.0,
                    interactive: true,
                    path,
                })
            })
            .collect()
    }

    /// Folders on screen take dropped files and open when the drag lingers on them.
    fn register_drop_targets(
        &self,
        cards: &[Card],
        model: &GridHitModel,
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
            cards
                .iter()
                .filter(|card| {
                    tab.entries
                        .get(card.entry)
                        .is_some_and(|file| matches!(file.kind(), FileKind::Dir))
                })
                .map(|card| DragHoverTarget {
                    id: DragHoverId::Folder(pane, card.path.clone()),
                    bounds: self
                        .slots(card, model.cell_bounds(card.pos))
                        .card
                        .intersect(&visible),
                    kind: DragHoverKind::Folder,
                    command: DragHoverCommand::NavigatePathIn(pane, card.path.clone()),
                    drop_command: Some(DragHoverDropCommand::TransferTo(card.path.clone())),
                })
                .collect()
        };
        for target in folders {
            app.register_drag_hover_target(target);
        }
    }

    fn slots(&self, card: &Card, cell: Bounds<Pixels>) -> CardSlots {
        CardSlots::new(cell, self.thumb, card.name.len(), self.zoom)
    }

    fn state_key(&self, what: &str) -> SharedString {
        SharedString::from(format!("grid-{what}-{}", self.pane.0))
    }

    fn paint_card(
        &self,
        card: &Card,
        cell: Bounds<Pixels>,
        ink: &Ink,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let z = self.zoom;
        let slots = self.slots(card, cell);
        let bounds = slots.card;
        let card_radius = Corners::all(px(kit::CARD_RADIUS * z));
        if card.raised > 0.0 {
            window.with_element_opacity(Some(card.raised), |window| {
                window.paint_drop_shadows(bounds, card_radius, &kit::card_shadow(ink.dark));
                window.paint_quad(gpui::quad(
                    bounds,
                    card_radius,
                    kit::raised_card(cx),
                    px(1.0),
                    ink.hairline,
                    Default::default(),
                ));
            });
        }

        let tile = if card.blinking {
            ink.accent.opacity(0.22)
        } else if card.selected && self.focused {
            ink.accent.opacity(if ink.dark { 0.26 } else { 0.13 })
        } else if card.selected {
            ink.pressed
        } else {
            ink.fill
        };
        paint_rounded(window, slots.tile, TILE_RADIUS * z, tile);
        if card.cursor && !card.selected {
            window.paint_quad(
                gpui::outline(bounds, ink.accent.opacity(0.65), Default::default())
                    .corner_radii(card_radius),
            );
        }
        if card.interactive {
            crate::ui::operation_feedback::paint_file_feedback(
                &self.app,
                &card.path,
                bounds,
                ink.accent,
                kit::CARD_RADIUS * z,
                window,
                cx,
            );
        }

        window.with_element_opacity(
            card.hidden.then_some(super::rename::HIDDEN_OPACITY),
            |window| {
                let art = self.paint_art(card, slots.tile, ink, window, cx);
                if card.symlink {
                    window.paint_layer(art, |window| {
                        super::rename::paint_symlink_badge(
                            window,
                            cx,
                            art,
                            kit::raised_card(cx),
                            ink.fg,
                        );
                    });
                }
                self.paint_label(card, &slots, ink, window, cx);
            },
        );

        // The empty box fades in with the card; a checked one stays.
        let check = if card.selected { 1.0 } else { card.raised };
        if let Some(slot) = slots.check(z).filter(|_| check > 0.0) {
            window.with_element_opacity(Some(check), |window| {
                window.paint_layer(slot, |window| {
                    let state = if card.selected {
                        CheckState::Checked
                    } else {
                        CheckState::Empty
                    };
                    selection_checkbox::paint(
                        window,
                        cx,
                        slot.center(),
                        CHECK * z,
                        state,
                        false,
                        card.checked_at,
                    );
                });
            });
        }
    }

    /// The picture, preview or type icon in its tile. Returns what it covers.
    fn paint_art(
        &self,
        card: &Card,
        tile: Bounds<Pixels>,
        ink: &Ink,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> Bounds<Pixels> {
        let (w, h) = (f32::from(tile.size.width), f32::from(tile.size.height));
        let edge = (w * 0.62).min(h * 0.82).round();
        let icon = Bounds::centered_at(tile.center(), size(px(edge), px(edge)));
        match &card.icon {
            FileIcon::PreviewTexture(texture) => {
                window.with_element_opacity(Some(card.art_opacity), |window| {
                    let slot = tile.inset(px((h * 0.08).max(3.0 * self.zoom)));
                    crate::ui::thumbs::paint_preview(window, texture, slot, ink.hairline)
                })
            }
            FileIcon::IconTexture(texture) => {
                let texture = texture.for_size(edge);
                let icon = crate::ui::thumbs::contain_bounds(&texture, icon);
                let _ = window.paint_image(icon, icon, Corners::default(), texture, 0, false);
                icon
            }
            FileIcon::Builtin { kind, .. } => {
                let glyph = if matches!(kind, FileKind::Dir) {
                    AtlasIcon::Folder
                } else {
                    AtlasIcon::File
                };
                paint_svg_icon(window, cx, icon, glyph.path(), ink.muted);
                icon
            }
        }
    }

    /// Name and details, centred. A selected name sits in a pill, like on the Mac.
    fn paint_label(
        &self,
        card: &Card,
        slots: &CardSlots,
        ink: &Ink,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let z = self.zoom;
        if !card.unnamed {
            if card.selected {
                let text_w = card.name.iter().map(line_width).fold(0.0, f32::max);
                let hug = size(px(text_w + 12.0 * z), slots.name.size.height + px(2.0 * z));
                let hug = Bounds::centered_at(slots.name.center(), hug);
                paint_rounded(window, hug, 5.0 * z, self.selection.0);
            }
            let mut slot = slots.name;
            slot.size.height = px(NAME_LINE * z);
            for line in &card.name {
                paint_centered(line, slot, window, cx);
                slot.origin.y += slot.size.height;
            }
        }
        for meta in &card.meta {
            let size = px(META_TEXT * z);
            let line = shape_text(meta.clone(), &self.font, size, ink.muted, window);
            if line_width(&line) <= f32::from(slots.meta.size.width) {
                paint_centered(&line, slots.meta, window, cx);
                break;
            }
        }
    }
}

fn paint_centered(line: &ShapedLine, slot: Bounds<Pixels>, window: &mut Window, cx: &mut GpuiApp) {
    let _ = line.paint(
        slot.origin,
        slot.size.height,
        TextAlign::Center,
        Some(slot.size.width),
        window,
        cx,
    );
}

impl Element for GridDgElement {
    type RequestLayoutState = ();
    type PrepaintState = GridDgPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(self.state_key("dg")))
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
        crate::perf::count("grid_dg.layout");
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
    ) -> GridDgPrepaint {
        crate::perf::count("grid_dg.prepaint");
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let empty = |hitbox| GridDgPrepaint {
            hitbox,
            cards: Vec::new(),
        };
        // A pane folding away is not worth shaping text for.
        if bounds.size.width < px(12.0) || bounds.size.height < px(12.0) {
            return empty(hitbox);
        }
        let Some(app_entity) = self.app.upgrade() else {
            return empty(hitbox);
        };
        let pane = self.pane;
        // The width is only certain here; cards fill it on the very same frame.
        let layout = self.layout.fit(f32::from(bounds.size.width));
        self.layout = layout;
        let viewport = Bounds::new(
            point(bounds.origin.x, bounds.origin.y + px(self.scroll_y)),
            size(bounds.size.width, px(self.viewport_h)),
        );
        let mut model = GridHitModel {
            presented: Vec::new(),
            bounds: viewport,
            pad_x: layout.pad_x,
            pad_y: layout.pad_y,
            scroll_x: 0.0,
            scroll_y: self.scroll_y,
            cell_w: layout.cell_w,
            cell_h: layout.cell_h,
            cols: layout.cols,
            major_rows: 0,
            pitch_y: layout.pitch_y(),
            pitch_x: layout.pitch_x(),
            visible: self.cells.clone(),
            start_idx: self.range.start,
            end_idx: self.range.end,
            total_count: self.cells.len(),
            bands: self.bands.clone(),
        };

        let has_drag = cx.has_active_drag();
        let now = Instant::now();
        let fg = cx.theme().foreground;
        let (mut cards, epoch, instant) = {
            let app = app_entity.read(cx);
            let epoch = app.state.tab_states.get(&pane).map_or(0, |tab| {
                super::details_element::row_content_epoch(tab, app.type_filters.get(&pane))
            });
            let instant = cx.reduce_motion()
                || app.rubber.is_some()
                || app.rename_edit.is_some()
                || app.is_drag_active(has_drag);
            (self.collect(&layout, fg, app, window), epoch, instant)
        };

        let motion = window.use_keyed_state(self.state_key("motion"), cx, |_, _| {
            GridMotion::<PathBuf>::new(layout.cols)
        });
        let targets: Vec<_> = cards
            .iter()
            .map(|card| (card.path.clone(), card.pos, card.at))
            .collect();
        let (places, mut moving) = motion.update(cx, |motion, _| {
            motion.sample(&targets, layout.cols, instant, now)
        });
        for (card, (_, place)) in cards.iter_mut().zip(places) {
            card.at = place;
        }

        let raise = window.use_keyed_state(self.state_key("raise"), cx, |_, _| {
            DisclosureMotion::<PathBuf>::new()
        });
        let hovered: Vec<_> = cards
            .iter()
            .map(|card| (card.path.clone(), card.hovered))
            .collect();
        let (raised, running) = raise.update(cx, |raise, _| raise.sample(&hovered, instant, now));
        moving |= running;

        let feedback = window.use_keyed_state(self.state_key("checks"), cx, |_, _| {
            selection_checkbox::SelectionFeedback::<PathBuf>::default()
        });
        let selection: Vec<_> = cards
            .iter()
            .map(|card| (card.path.clone(), card.selected))
            .collect();
        let checked = feedback.update(cx, |feedback, _| feedback.sample(&selection, now));

        let resources = window.use_keyed_state(self.state_key("thumbnails"), cx, |_, _| {
            ResourceFade::<PathBuf>::new()
        });
        let textures: Vec<_> = cards
            .iter()
            .map(|card| {
                let texture = match &card.icon {
                    FileIcon::PreviewTexture(texture) => Some(texture.id),
                    _ => None,
                };
                (card.path.clone(), texture)
            })
            .collect();
        let (art, running) = resources.update(cx, |fade, _| fade.sample(&textures, instant, now));
        moving |= running;
        for (((card, raised), checked_at), art) in
            cards.iter_mut().zip(raised).zip(checked).zip(art)
        {
            card.raised = raised;
            card.checked_at = checked_at;
            card.art_opacity = art;
        }

        model.presented = cards
            .iter()
            .map(|card| (card.pos, place_bounds(bounds.origin, card.at)))
            .collect();
        let visible = viewport.intersect(&window.content_mask().bounds);
        app_entity.update(cx, |app, cx| {
            let dragging = app.is_drag_active(has_drag);
            self.register_drop_targets(&cards, &model, visible, dragging, app);
            app.row_rects.borrow_mut().insert(
                pane,
                cards
                    .iter()
                    .zip(&model.presented)
                    .map(|(card, (_, bounds))| (card.entry, *bounds))
                    .collect(),
            );
            app.grid_hit.insert(pane, model);
            // Smooth wheel frames move content under a stationary marquee.
            app.refresh_rubber_for_pane(pane, cx);
        });

        let presence = window.use_keyed_state(self.state_key("presence"), cx, |_, _| {
            PresenceMotion::<PathBuf, Card>::new()
        });
        let epoch = crate::ui::dg::motion::presentation_epoch(
            epoch,
            &[self.scroll_y, layout.cell_h, self.viewport_h],
        );
        let (samples, running) = presence.update(cx, |presence, _| {
            let cards = cards.into_iter().map(|card| (card.path.clone(), card));
            presence.sample(cards.collect(), epoch, instant, now)
        });
        moving |= running;
        if moving {
            window.request_animation_frame();
        }
        let cards = samples
            .into_iter()
            .map(|sample| {
                let mut card = sample.value;
                card.opacity = sample.opacity;
                card.interactive = sample.interactive;
                if !sample.interactive {
                    card.cursor = false;
                    card.raised = 0.0;
                }
                card
            })
            .collect();
        GridDgPrepaint { hitbox, cards }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        prepaint: &mut GridDgPrepaint,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        crate::perf::count("grid_dg.paint");
        if prepaint.cards.is_empty() {
            return;
        }
        let ink = kit::ink(cx);
        for card in &prepaint.cards {
            let at = place_bounds(bounds.origin, card.at);
            // A raised card needs room for its shadow; the others share one draw order.
            let layer = if card.raised > 0.0 {
                at.dilate(px(24.0 * self.zoom))
            } else {
                at
            };
            let opacity = card.opacity * super::rename::cut_path_opacity(&self.app, &card.path, cx);
            window.with_element_opacity(Some(opacity), |window| {
                window.paint_layer(layer, |window| self.paint_card(card, at, &ink, window, cx));
            });
        }
        self.listen(prepaint.hitbox.clone(), window, cx);
    }
}

fn place_bounds(origin: gpui::Point<Pixels>, at: GridItemBounds) -> Bounds<Pixels> {
    Bounds::new(origin + point(px(at.x), px(at.y)), size(px(at.w), px(at.h)))
}

impl GridDgElement {
    /// One set of listeners for the whole grid.
    fn listen(&self, hitbox: Hitbox, window: &mut Window, cx: &mut GpuiApp) {
        let pane = self.pane;
        super::row::follow_pointer(
            self.app.clone(),
            pane,
            hitbox.clone(),
            hitbox.origin,
            |app| &mut app.grid_hover,
            move |app, at| app.grid_hit.get(&pane)?.hit_entry(at),
            window,
            cx,
        );

        let app = self.app.clone();
        let (thumb, zoom) = (self.thumb, self.zoom);
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let handled = app.update(cx, |app, cx| {
                let Some(model) = app.grid_hit.get(&pane) else {
                    return false;
                };
                if !model.bounds.contains(&ev.position) {
                    return false;
                }
                let hit = model.hit_entry(ev.position);
                match ev.button {
                    MouseButton::Left => {
                        // The checkbox adds to the selection or takes away from it.
                        let on_check = model.hit_visible_pos(ev.position).is_some_and(|pos| {
                            CardSlots::new(model.cell_bounds(pos), thumb, 1, zoom)
                                .check(zoom)
                                .is_some_and(|slot| {
                                    slot.dilate(px(4.0 * zoom)).contains(&ev.position)
                                })
                        });
                        let toggle = ev.modifiers.control || ev.modifiers.platform || on_check;
                        let clicks = if on_check { 1 } else { ev.click_count };
                        app.details_left_mouse_down(
                            pane,
                            hit,
                            ev.position,
                            ev.modifiers.shift,
                            toggle,
                            clicks,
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

impl App {
    pub(crate) fn render_grid_view_dg(
        &mut self,
        pane_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::perf::count("render.view.grid_dg");
        let view = cx.entity();
        let ink = kit::ink(cx);
        let on_accent = cx.theme().accent_foreground;
        let selection = self.selection_colors(pane_id, ink.accent, on_accent, ink.fg, ink.muted);
        let count = self.state.tab_states.get_mut(&pane_id).map_or(0, |ts| {
            ts.visible_indices();
            // Collapsed groups hide every file but still show their headers.
            ts.visible.len()
        });

        if count == 0 {
            self.grid_hit.remove(&pane_id);
            self.row_rects.borrow_mut().remove(&pane_id);
            if self
                .grid_hover
                .is_some_and(|(hover_pane, _)| hover_pane == pane_id)
            {
                self.grid_hover = None;
            }
            // Empty folders still accept drops and offer the background menu.
            return crate::ui::views::pane_background_interactions(
                v_flex()
                    .id(("pane", pane_id.0))
                    .size_full()
                    .overflow_hidden(),
                &view,
                pane_id,
            )
            .when(cfg!(windows), |el| {
                el.on_prepaint_child(zone_recorder(pane_id, &view))
            })
            .child(
                div()
                    .flex_1()
                    .on_prepaint_child(pane_bounds_recorder(pane_id, &view))
                    .children(self.empty_state(pane_id, cx)),
            )
            .into_any_element();
        }

        let thumb = self
            .tab_data_for(pane_id)
            .map_or(self.state.settings.thumbnail_size, |tab| tab.thumbnail_size);
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let spacing = self.state.settings.grid_spacing;
        let pane_w = self
            .state
            .tab_states
            .get(&pane_id)
            .map(|ts| ts.last_pane_width)
            .filter(|&w| w > 1.0)
            .unwrap_or_else(|| (f32::from(window.viewport_size().width) - 217.0).max(0.0));
        let layout = GridLayout::new(pane_w, thumb, spacing, zoom);
        let cols = layout.cols;
        let pitch_y = layout.pitch_y();

        let scroll = self.scroll_handle_for(pane_id);
        let base_scroll = scroll.0.borrow().base_handle.clone();
        let mut scroll_y = (-f32::from(base_scroll.offset().y)).max(0.0);
        let viewport_h = {
            let tracked = f32::from(base_scroll.bounds().size.height);
            if tracked > 1.0 {
                tracked
            } else {
                f32::from(window.viewport_size().height)
            }
        };
        // Windows sends 3 lines per wheel notch: a third of a row each makes one notch
        // advance one row, like the other views.
        base_scroll.set_line_scroll_height(px(pitch_y / 3.0));

        // Headers are bands between rows, so cards keep their full pitch.
        let group_cells =
            self.grouped_cells(pane_id, atlas_model::grouping::GroupFlow::Wrap { cols });
        let cells = match &group_cells {
            Some(groups) => groups.cells.clone(),
            None => self
                .state
                .tab_states
                .get(&pane_id)
                .map(|ts| ts.visible.clone())
                .unwrap_or_default(),
        };
        let band_h = GROUP_BAND_H * zoom;
        let bands = group_cells
            .as_ref()
            .map_or_else(Default::default, |groups| {
                atlas_model::grouping::RowBands::new(
                    groups
                        .headers
                        .iter()
                        .map(|header| header.cell / cols)
                        .collect(),
                    band_h,
                )
            });
        let count = cells.len();
        let rows = count.div_ceil(cols);
        let content_h = if rows == 0 && bands.is_empty() {
            0.0
        } else {
            layout.pad_y * 2.0 + rows as f32 * pitch_y + bands.total() + kit::LIST_BOTTOM * zoom
        };
        let max_scroll = self.file_scroll_max(content_h, viewport_h);
        if scroll_y > max_scroll {
            let offset = base_scroll.offset();
            base_scroll.set_offset(gpui::point(offset.x, gpui::px(-max_scroll)));
            scroll_y = max_scroll;
        }

        // The range is computed from the offset at render time while smooth
        // scrolling keeps moving in prepaint. Overscan one row on *both* edges so
        // scrolling up never exposes an unpainted strip at the top.
        let start_row = bands
            .row_at(scroll_y - layout.pad_y, pitch_y)
            .saturating_sub(1);
        let end_row = bands.rows_through(scroll_y + viewport_h - layout.pad_y, pitch_y) + 1;
        let start = (start_row * cols).min(count);
        let end = ((end_row * cols).min(count)).max(start);

        // Look ahead a full viewport on both sides so thumbnails are decoded
        // before their rows scroll in, whichever way the user is heading.
        let ahead_rows = ((viewport_h / pitch_y.max(1.0)).ceil() as usize).max(2);
        let ahead_start = (start_row.saturating_sub(ahead_rows) * cols).min(count);
        let ahead_end = (((end_row + ahead_rows) * cols).min(count)).max(end);
        self.prepare_grid_cells(pane_id, &cells, start..end, ahead_start..ahead_end);
        if thumb >= META_MIN {
            self.count_visible_folders(pane_id, &cells[start..end]);
        }

        let rename = (start..end).find_map(|pos| {
            let entry = *cells.get(pos)?;
            let input = super::rename::active_input(self, pane_id, entry)?;
            let (x, y) = layout.origin(pos);
            let card = Bounds::new(
                point(px(x), px(y + bands.shift(pos / cols))),
                size(px(layout.cell_w), px(layout.cell_h)),
            );
            let name = CardSlots::new(card, thumb, 1, zoom).name;
            // A long name spreads over those of its neighbours, within the pane.
            let room = pane_w - layout.pad_x * 2.0;
            let value = input.read(cx).value();
            let width = super::rename::input_width(
                &value,
                room,
                px(NAME_TEXT * zoom),
                FontWeight::MEDIUM,
                window,
            );
            let width = px(width).max(name.size.width);
            let left = (name.center().x - width / 2.0)
                .min(px(layout.pad_x + room) - width)
                .max(px(layout.pad_x));
            let field = Bounds::new(point(left, name.origin.y), size(width, name.size.height));
            let input = super::rename::centered_input_element(
                &input,
                &view,
                name.size.height,
                px(NAME_TEXT * zoom),
                width,
                window,
                cx,
            );
            Some((field, input))
        });

        let surface = GridDgElement {
            pane: pane_id,
            app: view.downgrade(),
            cells: cells.clone(),
            range: start..end,
            layout,
            bands: bands.clone(),
            thumb,
            scroll_y,
            viewport_h,
            zoom,
            selection,
            focused: pane_id == self.state.focused_tile,
            font: window.text_style().font(),
            field: rename.as_ref().map(|(field, _)| *field),
        };

        let rename_overlay = rename.map(|(field, input)| {
            div()
                .absolute()
                .left(field.origin.x)
                .top(field.origin.y)
                .w(field.size.width)
                .h(field.size.height)
                .font_weight(FontWeight::MEDIUM)
                .child(input)
        });

        let drag_layer = div()
            .id(("grid-dg-drag-layer", pane_id.0))
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(content_h))
            .opacity(0.0)
            .on_file_drag_grid(view.clone(), pane_id);

        let tooltip = self
            .grid_hover
            .filter(|(hover_pane, _)| *hover_pane == pane_id && self.ctx_menu.is_none())
            .and_then(|(_, entry)| {
                let file = self.state.tab_states.get(&pane_id)?.entries.get(entry)?;
                let told = super::row::Told {
                    size: thumb >= META_MIN,
                    ..Default::default()
                };
                super::row::tooltip("grid", pane_id, entry, file, told)
            });

        let group_overlays = group_cells.as_ref().map_or_else(Vec::new, |groups| {
            let colors = crate::ui::group_header::GroupHeaderColors {
                fg: ink.fg,
                muted: ink.muted,
            };
            groups
                .headers
                .iter()
                .enumerate()
                .map(|(k, header)| {
                    let top = px(layout.pad_y + bands.band_top(k, pitch_y));
                    crate::ui::group_header::group_header(
                        pane_id,
                        header,
                        &view,
                        colors,
                        (px(0.0), top, None, px(band_h)),
                    )
                })
                .collect::<Vec<_>>()
        });
        let scroll_view = view.clone();
        let inner = div()
            .id(("anim-grid-dg-scroll", pane_id.0))
            .size_full()
            .overflow_y_scroll()
            .overflow_fade(crate::ui::kit::soft_top(&base_scroll))
            .track_scroll(&base_scroll)
            .on_mouse_down(
                MouseButton::Left,
                crate::ui::views::on_pane_rubber_mouse_down(&view, pane_id),
            )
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
                    .child(surface)
                    .children(rename_overlay)
                    .child(drag_layer)
                    .children(group_overlays),
            )
            .into_any_element();

        let zone_view = view.clone();
        let prepaint_view = view.clone();
        crate::ui::views::pane_background_interactions(
            v_flex()
                .id(("pane", pane_id.0))
                .size_full()
                .overflow_hidden()
                .min_w(px(0.))
                .min_h(px(0.)),
            &view,
            pane_id,
        )
        .on_prepaint_child(move |bounds: Bounds<Pixels>, _window, cx| {
            crate::perf::count("prepaint.grid_dg_pane");
            let width = f32::from(bounds.size.width);
            if GridLayout::new(width, thumb, spacing, zoom).cols != cols {
                prepaint_view.update(cx, |app, cx| {
                    if let Some(ts) = app.state.tab_states.get_mut(&pane_id) {
                        ts.last_pane_width = width;
                    }
                    app.notify_pane(pane_id, cx);
                });
            }
        })
        .when(cfg!(windows), |el| {
            el.on_prepaint_child(zone_recorder(pane_id, &zone_view))
        })
        .child(timed_layout_region(
            "pane.viewport",
            PANE_VIEWPORT_TIMINGS,
            div()
                .flex_1()
                .min_h(px(0.))
                .relative()
                .on_prepaint_child(pane_bounds_recorder(pane_id, &view))
                .child(layout_region(
                    "pane.viewport_body",
                    self.transition_viewport(pane_id, inner),
                ))
                .children(tooltip)
                .vertical_scrollbar(&base_scroll),
        ))
        .into_any_element()
    }

    /// Asks for the item counts written under the folders on screen.
    fn count_visible_folders(&mut self, pane: TabId, cells: &[usize]) {
        let folders: Vec<_> = self
            .state
            .tab_states
            .get(&pane)
            .into_iter()
            .flat_map(|tab| cells.iter().filter_map(|&entry| tab.entries.get(entry)))
            .filter(|file| matches!(file.kind(), FileKind::Dir))
            .map(|file| file.path())
            .collect();
        self.count_folders(folders);
    }

    pub(crate) fn prepare_grid_cells(
        &mut self,
        pane_id: TabId,
        cells: &[usize],
        range: std::ops::Range<usize>,
        prefetch: std::ops::Range<usize>,
    ) {
        #[cfg(feature = "provider-host")]
        if self.tab_data_for(pane_id).is_some_and(|pane| {
            matches!(
                pane.location,
                atlas_model::location::Location::Remote { .. }
            )
        }) {
            return;
        }
        let windows_theme = self.native_file_icons();
        let mut type_icon_paths: Vec<std::path::PathBuf> = Vec::new();
        let (to_request, to_request_ext, to_request_shell, request_folder_icon, all_visible) = {
            let Some(ts) = self.state.tab_states.get(&pane_id) else {
                return;
            };
            // Every request carries `ahead`: true for prefetch-only cells, which
            // never take the last decode slots from what is on screen.
            let mut imgs: Vec<(std::path::PathBuf, bool)> = Vec::new();
            let mut exts: Vec<(
                std::path::PathBuf,
                String,
                std::collections::HashMap<String, std::path::PathBuf>,
                bool,
            )> = Vec::new();
            // Windows: non-native-image files routed through IShellItemImageFactory.
            let mut shell_paths: Vec<(std::path::PathBuf, bool, bool)> = Vec::new();
            let mut request_folder_icon = false;
            let mut all_visible = Vec::new();
            for vi in prefetch_order(range.clone(), prefetch) {
                let ahead = !range.contains(&vi);
                let Some(&entry_idx) = cells.get(vi) else {
                    continue;
                };
                if atlas_model::grouping::is_virtual_cell(entry_idx) {
                    continue;
                }
                let Some(entry) = ts.entries.get(entry_idx) else {
                    continue;
                };
                if entry.kind() == FileKind::Dir {
                    if let Some(icon_path) = self.state.settings.custom_folder_icon(&entry.path()) {
                        all_visible.push(icon_path.clone());
                        if !self.thumb_textures.contains_key(&icon_path) {
                            imgs.push((icon_path, ahead));
                        }
                    } else {
                        request_folder_icon |= windows_theme;
                    }
                    continue;
                }

                if entry.kind() != FileKind::File {
                    continue;
                }
                #[cfg(target_os = "windows")]
                let request_native_icon = windows_theme
                    || (self.state.settings.native_executable_icons
                        && entry
                            .extension()
                            .as_deref()
                            .is_some_and(atlas_model::settings::is_native_executable_ext));
                #[cfg(not(target_os = "windows"))]
                let request_native_icon = windows_theme;
                if request_native_icon {
                    type_icon_paths.push(entry.path());
                }

                let thumbable = is_thumbnailable(entry);
                #[cfg(target_os = "windows")]
                let shell_thumbable = !thumbable
                    && entry
                        .extension()
                        .as_deref()
                        .is_some_and(is_windows_shell_thumbnail_ext);
                #[cfg(not(target_os = "windows"))]
                let shell_thumbable = false;

                if thumbable {
                    all_visible.push(entry.path());
                    if !self.thumb_textures.contains_key(&entry.path()) {
                        imgs.push((entry.path(), ahead));
                    }
                } else if shell_thumbable {
                    all_visible.push(entry.path());
                    if !self.thumb_textures.contains_key(&entry.path()) {
                        shell_paths.push((entry.path(), false, ahead));
                    }
                } else if self.thumb_textures.contains_key(&entry.path()) {
                    all_visible.push(entry.path());
                } else {
                    let ext_cmd = entry.extension().as_deref().and_then(|ext| {
                        self.ext_registry
                            .thumbnailer_for(ext)
                            .map(|cmd| (cmd.command.run.clone(), cmd.tools))
                    });
                    if let Some((run, tools)) = ext_cmd {
                        all_visible.push(entry.path());
                        exts.push((entry.path(), run, tools, ahead));
                    }
                }
            }
            (imgs, exts, shell_paths, request_folder_icon, all_visible)
        };

        // Each pane owns its slice; the decode workers see the union so one grid
        // never cancels another pane's pending thumbnails.
        self.thumb_wanted_by_pane.insert(pane_id, all_visible);
        let panes = &self.state.tab_states;
        self.thumb_wanted_by_pane
            .retain(|pane, _| panes.contains_key(pane));
        {
            let mut wanted = self
                .thumb_wanted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            wanted.clear();
            for paths in self.thumb_wanted_by_pane.values() {
                wanted.extend(paths.iter().cloned());
            }
        }
        #[cfg(target_os = "windows")]
        if request_folder_icon {
            self.request_shell_folder_icon();
        }
        #[cfg(target_os = "windows")]
        for path in &type_icon_paths {
            self.request_shell_type_icon(path);
        }
        #[cfg(not(target_os = "windows"))]
        drop(type_icon_paths);
        for (path, ahead) in to_request {
            if !(ahead
                && self.native_thumb_inflight + PREFETCH_HEADROOM >= MAX_NATIVE_THUMB_INFLIGHT)
            {
                self.request_thumbnail(&path);
            }
        }
        for (path, run, tools, ahead) in to_request_ext {
            if !(ahead
                && self.ext_thumb_inflight.len() + PREFETCH_HEADROOM >= MAX_EXT_THUMB_INFLIGHT)
            {
                self.request_ext_thumbnail(&path, run, tools);
            }
        }
        #[cfg(target_os = "windows")]
        for (path, allow_icon, ahead) in to_request_shell {
            if ahead && self.ext_thumb_inflight.len() + PREFETCH_HEADROOM >= MAX_EXT_THUMB_INFLIGHT
            {
                continue;
            }
            if allow_icon {
                self.request_shell_thumbnail_or_icon(&path);
            } else {
                self.request_visible_shell_thumbnail(&path);
            }
        }
        #[cfg(not(target_os = "windows"))]
        drop(to_request_shell);
    }
}

/// Decode slots always kept free for on-screen cells while prefetching.
const PREFETCH_HEADROOM: usize = 4;
use crate::ui::thumbs::{MAX_EXT_THUMB_INFLIGHT, MAX_NATIVE_THUMB_INFLIGHT};

/// Cells to request, nearest first: the visible range, then the prefetch margin
/// alternating below/above so whichever direction the user scrolls is already warm.
fn prefetch_order(visible: std::ops::Range<usize>, window: std::ops::Range<usize>) -> Vec<usize> {
    let mut order: Vec<usize> = visible.clone().collect();
    let mut below = visible.end..window.end.max(visible.end);
    let mut above = window.start.min(visible.start)..visible.start;
    loop {
        let (next_below, next_above) = (below.next(), above.next_back());
        if next_below.is_none() && next_above.is_none() {
            break;
        }
        order.extend(next_below);
        order.extend(next_above);
    }
    order
}

/// Whether this entry should get a downscaled thumbnail (an image or audio file).
fn is_thumbnailable(entry: &atlas_model::file_entry::FileEntry) -> bool {
    matches!(entry.kind(), FileKind::File)
        && entry.extension().as_deref().is_some_and(|e| {
            atlas_model::preview_cache::is_image_ext(e)
                || atlas_model::preview_cache::is_audio_ext(e)
        })
}

#[cfg(target_os = "windows")]
fn is_windows_shell_thumbnail_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "3fr"
            | "3gp"
            | "arw"
            | "asf"
            | "avi"
            | "avif"
            | "cr2"
            | "cr3"
            | "crw"
            | "dng"
            | "flv"
            | "heic"
            | "heif"
            | "iiq"
            | "m2ts"
            | "m4v"
            | "mkv"
            | "mov"
            | "mp4"
            | "mpeg"
            | "mpg"
            | "mts"
            | "nef"
            | "orf"
            | "pdf"
            | "pef"
            | "psd"
            | "raf"
            | "rw2"
            | "srw"
            | "tga"
            | "ts"
            | "vob"
            | "webm"
            | "wmv"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_the_pane_and_reflow_by_whole_columns() {
        let layout = |width| GridLayout::new(width, 144.0, 10.0, 1.0);
        for width in [60.0, 164.0, 317.0, 318.0, 900.0, 1500.0] {
            let grid = layout(width);
            let right = grid.origin(grid.cols - 1).0 + grid.cell_w;
            assert!((right - (width - PAD_X)).abs() < 0.01, "{width}: {grid:?}");
        }
        assert_eq!((layout(317.0).cols, layout(318.0).cols), (1, 2));
        // A pane too narrow for one card still shows one, smaller.
        assert_eq!(layout(60.0).cell_w, 40.0);
        // Positions run left to right, then down.
        let grid = layout(900.0);
        assert_eq!(grid.cols, 5);
        assert_eq!(grid.origin(6).0, grid.origin(1).0);
        assert_eq!(grid.origin(6).1, PAD_Y + grid.pitch_y());
    }

    #[test]
    fn a_card_is_its_tile_and_its_label_at_any_zoom() {
        for (thumb, zoom) in [(144.0, 1.0), (64.0, 1.5), (384.0, 2.0)] {
            let grid = GridLayout::new(1600.0, thumb, 10.0, zoom);
            let card = Bounds::new(
                point(px(20.0), px(30.0)),
                size(px(grid.cell_w), px(grid.cell_h)),
            );
            let slots = CardSlots::new(card, thumb, 2, zoom);
            let ratio = (thumb - 2.0 * CARD_PAD) * TILE_RATIO * zoom;
            assert!((f32::from(slots.tile.size.height) - ratio).abs() < 0.01);
            assert!(slots.name.top() > slots.tile.bottom());
            assert!((slots.card.bottom() - card.bottom()).abs() < px(0.01));
            // A short name gives its second line back: the card hugs what it shows.
            let short = CardSlots::new(card, thumb, 1, zoom);
            assert_eq!(short.tile, slots.tile);
            assert!(short.card.bottom() < card.bottom());
            assert_eq!(slots.check(zoom).is_some(), thumb >= 104.0);
        }
    }
}

#[cfg(test)]
mod prefetch_tests {
    use super::prefetch_order;

    #[test]
    fn prefetch_requests_visible_first_then_alternates_outward() {
        assert_eq!(prefetch_order(4..6, 2..9), vec![4, 5, 6, 3, 7, 2, 8]);
        assert_eq!(prefetch_order(0..2, 0..5), vec![0, 1, 2, 3, 4]);
        assert_eq!(prefetch_order(3..3, 3..3), Vec::<usize>::new());
    }
}
