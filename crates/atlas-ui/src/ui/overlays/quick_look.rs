//! Quick Look: Space shows the selected item in a panel that grows out of it and goes back
//! into it. The panel has an entity of its own, so its motion repaints nothing else; the
//! view behind keeps the selection, and the arrow keys still move it.

use crate::app::{App, PreviewEditor};
use crate::input::action::Action;
use crate::ui::dg::motion::RetainedSpring;
use crate::ui::icons::AtlasIcon;
use crate::ui::kit::{self, Ink};
use crate::ui::preview_content::{fact_rows, fitted_art, page_size, Item, Stage, Subject, Visual};
use crate::ui::preview_image::{Frame, Placement};
use crate::ui::thumbs::thumbnail_size;
use crate::ui::views::details::{ICON_X, TABLE_ICON};
use crate::ui::window_chrome::Caption;
use crate::ui::{rem_px, rem_px_abs};
use atlas_model::layout_tree::TileId;
use atlas_model::preview_cache::is_audio_ext;
use atlas_model::settings::ViewMode;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    canvas, deferred, div, img, point, px, size, AnyElement, Bounds, Context, Corners, Edges,
    Entity, FontWeight, Hsla, KeyDownEvent, KeystrokeEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point, RenderImage, ScrollDelta,
    ScrollWheelEvent, SharedString, Subscription, WeakEntity, Window,
};
use gpui_component::button::Button;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

// Sizes are in points, as everywhere: the interface zoom multiplies them.
const BAR: f32 = 40.0;
/// Panel of what has neither a picture nor text: an icon beside what is known.
const CARD: (f32, f32) = (560.0, 240.0);
const CARD_SIDE: f32 = 36.0;
const ICON: f32 = 160.0;
/// The title and its buttons need this much, however small the picture.
const LEAST: (f32, f32) = (420.0, 200.0);

/// Icon of a row in each view, from the left of the row, and its edge: the journey starts and
/// ends there. These are the numbers of `views/{list,miller,tree}_dg.rs`.
const LIST_ICON: (f32, f32) = (6.0, 18.0);
const COLUMN_ICON: (f32, f32) = (16.0, 18.0);
const TREE_ICON: (f32, f32) = (28.0, 18.0);
const TREE_INDENT: f32 = 18.0;

pub(crate) struct QuickLook {
    app: WeakEntity<App>,
    /// 0 over the item, 1 in the middle of the window.
    open: RetainedSpring,
    was_open: bool,
    /// Time of the last frame, and the time its motion goes by.
    drawn: Instant,
    clock: Instant,
    /// Picture or icon of the item in the view behind, when it can be seen.
    item: Option<Bounds<Pixels>>,
    /// Kept for the way back, when nothing may be selected any more.
    shown: Option<Subject>,
    /// Size of what is shown, kept while the next preview loads.
    size: Option<(f32, f32)>,
    placement: Placement,
    /// The picture follows the hand; otherwise it glides to its place.
    by_hand: bool,
    frame: Option<Frame>,
    drag: Option<Point<Pixels>>,
    editor: Option<PreviewEditor>,
    /// Application that opens each kind of file, once the system has said.
    pub(crate) opens_with: HashMap<String, Option<SharedString>>,
    _keys: Subscription,
}

impl Render for QuickLook {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.weak_entity();
        match self.app.upgrade() {
            Some(app) => app.update(cx, |app, cx| self.draw(app, &look, window, cx)),
            None => div().into_any_element(),
        }
    }
}

/// What fills the panel under its title bar.
enum Body {
    Picture {
        texture: Arc<RenderImage>,
        natural: (f32, f32),
    },
    Page,
    /// A page or a picture still being read.
    Awaited,
    /// Icon, or the cover of a record.
    Card(Option<Arc<RenderImage>>),
}

impl QuickLook {
    fn new(
        app: &Entity<App>,
        item: Option<Bounds<Pixels>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(app, |_, _, cx| cx.notify()).detach();
        // The arrows belong to the view behind even after a click in a text, which would
        // otherwise take them first.
        let own_window = window.window_handle();
        let now = Instant::now();
        let arrows = cx.listener(move |look, event: &KeystrokeEvent, window, cx| {
            let Some(app) = look.app.upgrade() else {
                return;
            };
            if window.window_handle() == own_window
                && !event.keystroke.modifiers.modified()
                && app.update(cx, |app, cx| app.quick_look_step(&event.keystroke.key, cx))
            {
                cx.stop_propagation();
            }
        });
        Self {
            app: app.downgrade(),
            open: RetainedSpring::new(0.0, now),
            was_open: true,
            drawn: now,
            clock: now,
            item,
            shown: None,
            size: None,
            placement: Placement::FIT,
            by_hand: false,
            frame: None,
            drag: None,
            editor: None,
            opens_with: HashMap::new(),
            _keys: cx.intercept_keystrokes(arrows),
        }
    }

    fn draw(
        &mut self,
        app: &mut App,
        look: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<App>,
    ) -> AnyElement {
        let instant = app.still();
        let is_open = app.quick_look_open;
        if is_open {
            app.sync_active_preview_gpui();
            if let Some(subject) = app.preview_subject().filter(|subject| !subject.browsed) {
                if self.shown.as_ref().map(|shown| &shown.paths) != Some(&subject.paths) {
                    self.placement = Placement::FIT;
                    self.drag = None;
                }
                self.shown = Some(subject);
            }
        }
        if self.was_open != is_open {
            self.was_open = is_open;
            if !is_open {
                // The view may have scrolled, or shows another item by now.
                self.item = app.selected_item_rect(app.state.focused_tile);
                self.placement = Placement::FIT;
                self.by_hand = false;
                self.drag = None;
            }
        }
        let now = Instant::now();
        self.clock += counted(now.saturating_duration_since(self.drawn));
        self.drawn = now;
        let (open, moving) = self.open.sample_with_precision(
            if is_open { 1.0 } else { 0.0 },
            instant,
            self.clock,
            kit::SHEET.config(),
            0.001,
        );
        if moving {
            window.request_animation_frame();
        }
        let Some(subject) = self.shown.clone().filter(|_| is_open || moving) else {
            let app = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = app.update(cx, |app, cx| {
                    if !app.quick_look_open {
                        app.quick_look = None;
                        cx.notify();
                    }
                });
            });
            return div().into_any_element();
        };

        let zoom = app.state.settings.global_zoom;
        let room = window.viewport_size();
        let room = (f32::from(room.width) / zoom, f32::from(room.height) / zoom);
        // A large picture stops beside the window buttons, where the window leaves room for both.
        let across = if kit::narrow(window) {
            room.0 - 32.0
        } else {
            (room.0 * 0.8).min(room.0 - 2.0 * crate::ui::window_chrome::CONTROLS_WIDTH)
        };
        let most = (across, room.1 * 0.8);
        let ink = kit::ink(cx);
        let locked = subject
            .single()
            .is_some_and(|item| atlas_core::vault::is_private_path(&item.path));
        let stage = match subject.single().filter(|_| !locked) {
            Some(item) => {
                app.preview_stage("quick-look", item, f32::INFINITY, !instant, window, cx)
            }
            None => Stage {
                visual: Visual::Icon,
                opacity: 1.0,
                settled: true,
            },
        };
        let is_sound = subject
            .single()
            .is_some_and(|item| is_audio_ext(item.extension()));
        let body = match stage.visual {
            Visual::Picture { texture, .. } if is_sound => Body::Card(Some(texture)),
            Visual::Picture {
                texture, natural, ..
            } => Body::Picture { texture, natural },
            Visual::Page => Body::Page,
            Visual::Icon if !stage.settled && subject.single().is_some_and(Item::has_content) => {
                Body::Awaited
            }
            Visual::Icon => Body::Card(None),
        };
        let wanted = match &body {
            Body::Picture { natural, .. } => {
                let (width, height) = thumbnail_size(natural.0, natural.1, most.0, most.1);
                (width.max(LEAST.0), height.max(LEAST.1))
            }
            Body::Page | Body::Awaited => {
                let result = app.state.preview.results.get(&app.state.focused_tile);
                let known = result.filter(|_| matches!(body, Body::Page));
                let (width, height) = page_size(known);
                (
                    width.clamp(LEAST.0, most.0.max(LEAST.0)),
                    height.clamp(LEAST.1, most.1.max(LEAST.1)),
                )
            }
            Body::Card(_) => CARD,
        };
        if stage.settled || self.size.is_none() {
            self.size = Some(wanted);
        }
        let wanted = self.size.unwrap_or(wanted);

        // One spring for all that changes shape, so nothing drifts apart on the way.
        let mut glide = |part: &'static str, value: f32| {
            100.0 * kit::glide(part, value / 100.0, kit::SHEET, instant, window, cx)
        };
        let width = glide("quick-look-width", wanted.0.min(room.0 - 32.0));
        let height = glide("quick-look-height", wanted.1.min(room.1 - BAR - 32.0));
        // Where the picture or the icon ends up, from the middle of the content.
        let (art_x, art_width, art_height) = match &body {
            Body::Picture { natural, .. } => {
                let (width, height) = thumbnail_size(natural.0, natural.1, width, height);
                (0.0, width, height)
            }
            Body::Page | Body::Awaited => (0.0, ICON, ICON),
            Body::Card(_) => ((ICON - width.min(CARD.0)) * 0.5 + CARD_SIDE, ICON, ICON),
        };
        let art_x = glide("quick-look-art-x", art_x);
        let art_width = glide("quick-look-art-width", art_width);
        let art_height = glide("quick-look-art-height", art_height);

        let panel = Bounds::new(
            point((room.0 - width) * 0.5, (room.1 - height - BAR) * 0.5),
            size(width, height + BAR),
        )
        .map(|part| px(part * zoom));
        let art_place = Bounds::new(
            point(
                (width - art_width) * 0.5 + art_x,
                BAR + (height - art_height) * 0.5,
            ),
            size(art_width, art_height),
        );
        let (scale, offset) = match self.item {
            Some(item) => {
                let art_bounds = art_place.map(|part| px(part * zoom)) + panel.origin;
                flight(open, item, panel, art_bounds)
            }
            // Out of sight: it appears where it is, like any dialog.
            None => (0.94 + 0.06 * open, Point::default()),
        };
        // Opaque early on the way out of the item, so it never mixes with the list behind.
        let shine = if self.item.is_some() {
            open * 3.5
        } else {
            open
        };

        // The item itself makes the journey. A page closes over its icon; a picture stays in
        // front until the panel shows the same one in the same place.
        let in_front = !matches!(body, Body::Page | Body::Awaited);
        let traveller = (self.item.is_some() && moving).then(|| {
            // Without a shadow of its own, which would darken the picture it dissolves into.
            let bare = |texture: &Arc<RenderImage>, radius: f32| {
                img(texture.clone())
                    .size_full()
                    .rounded(rem_px(radius))
                    .into_any_element()
            };
            let traveller = match &body {
                Body::Picture { texture, .. } => {
                    let radius = 4.0 + (kit::CARD_RADIUS - 4.0) * open.clamp(0.0, 1.0);
                    bare(texture, radius / scale.max(0.01))
                }
                Body::Card(Some(cover)) => bare(cover, 5.0),
                Body::Card(None) | Body::Page | Body::Awaited => emblem(app, &subject, None, ink),
            };
            // It leaves and lands over its double, badges included.
            let leaving = open * 40.0;
            let arriving = if in_front { (1.0 - open) * 3.0 } else { 1.0 };
            div()
                .opacity(leaving.min(arriving).clamp(0.0, 1.0))
                .absolute()
                .left(rem_px(art_place.origin.x))
                .top(rem_px(art_place.origin.y))
                .w(rem_px(art_width))
                .h(rem_px(art_height))
                .flex()
                .items_center()
                .justify_center()
                .child(traveller)
        });
        let (front, back) = if in_front {
            (traveller, None)
        } else {
            (None, traveller)
        };
        if !app.preview_visible_for_focused() {
            app.release_previews(window);
        }
        let bar = self.title_bar(&subject, width, look, cx);
        self.frame = None;
        let edge_to_edge = matches!(body, Body::Picture { .. });
        let content = match body {
            Body::Picture { texture, natural } => {
                let (fit_width, fit_height) = thumbnail_size(natural.0, natural.1, width, height);
                // A thumbnail standing in does not know the actual size of the picture.
                let known = app.current_preview().is_some();
                let top = panel.top() + px(BAR * zoom);
                self.frame = Some(Frame {
                    bounds: Bounds::from_corners(point(panel.left(), top), panel.bottom_right()),
                    fit: (fit_width * zoom, fit_height * zoom),
                    actual: if known { natural.0 / fit_width } else { 1.0 },
                });
                self.picture(texture, &subject, look, instant, window, cx)
            }
            Body::Page => div()
                .size_full()
                .border_t_1()
                .border_color(ink.hairline)
                .child(app.preview_page(
                    "quick-look-page",
                    13.0,
                    24.0,
                    &mut self.editor,
                    window,
                    cx,
                ))
                .into_any_element(),
            Body::Awaited => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(emblem(app, &subject, None, ink))
                .into_any_element(),
            Body::Card(cover) => card(app, &subject, cover, locked, ink),
        };

        let sheet = kit::floating(v_flex().size_full(), kit::CARD_RADIUS, cx)
            .opacity(shine.clamp(0.0, 1.0))
            .child(bar)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .when(!edge_to_edge, |content| content.overflow_hidden())
                    .opacity(stage.opacity)
                    .child(content),
            );
        let dim = cx.theme().overlay.opacity(0.35 * open.clamp(0.0, 1.0));
        let focus = app.overlay_focus(cx);
        let title = subject.title();
        let layer = div()
            .id("quick-look")
            .accessibility_id("quick-look")
            .absolute()
            .inset_0()
            .size_full()
            .text_size(rem_px(13.0))
            .bg(dim)
            .when(is_open, |layer| {
                layer
                    .role(gpui::Role::Dialog)
                    .aria_label(title)
                    .track_focus(&focus)
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, _, cx| {
                            app.quick_look_open = false;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(Caption {
                        app: cx.entity(),
                        strip: true,
                    })
            })
            .child(
                div()
                    .id("quick-look-panel")
                    .absolute()
                    .left(panel.left())
                    .top(panel.top())
                    .w(panel.size.width)
                    .h(panel.size.height)
                    .paint_offset(offset)
                    .scale(scale)
                    .when(is_open, |panel| {
                        panel
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .children(back)
                    .child(sheet)
                    .children(front),
            );
        deferred(layer).into_any_element()
    }

    fn title_bar(
        &mut self,
        subject: &Subject,
        width: f32,
        look: &WeakEntity<Self>,
        cx: &mut Context<App>,
    ) -> AnyElement {
        let close = rust_i18n::t!("inspector_close").into_owned();
        let close = kit::tool_button("quick-look-close", AtlasIcon::X, false, true, cx)
            .accessibility_id("quick-look-close")
            .role(gpui::Role::Button)
            .aria_label(close)
            .on_click(cx.listener(|app, _, _, cx| {
                app.quick_look_open = false;
                cx.notify();
            }));
        let open = subject.single().map(|item| {
            let with = self.default_app(item, look, cx).filter(|_| width > 520.0);
            let label = with.map_or_else(
                || rust_i18n::t!("inspector_open"),
                |name| rust_i18n::t!("quick_look_open_with", app = name),
            );
            Button::new("quick-look-open")
                .small()
                .label(label.into_owned())
                .on_click(cx.listener(|app, _, _, cx| {
                    app.open_from_quick_look();
                    cx.notify();
                }))
        });
        h_flex()
            .flex_none()
            .w_full()
            .h(rem_px(BAR))
            .pl(rem_px(14.0))
            .pr(rem_px(6.0))
            .gap(rem_px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(subject.title()),
            )
            .children(open)
            .child(close)
            .into_any_element()
    }

    /// Asks the system once for each kind of file, away from the interface.
    fn default_app(
        &mut self,
        item: &Item,
        look: &WeakEntity<Self>,
        cx: &Context<App>,
    ) -> Option<SharedString> {
        let kind = item.extension.clone().filter(|_| !item.is_dir())?;
        if let Some(known) = self.opens_with.get(&kind) {
            return known.clone();
        }
        self.opens_with.insert(kind.clone(), None);
        let (look, path) = (look.clone(), item.path.clone());
        let asked = cx.background_spawn(async move { default_app(&path) });
        cx.spawn(async move |_, cx| {
            if let Some(name) = asked.await {
                let _ = look.update(cx, |look, cx| {
                    look.opens_with.insert(kind, Some(name.into()));
                    cx.notify();
                });
            }
        })
        .detach();
        None
    }

    fn picture(
        &self,
        texture: Arc<RenderImage>,
        subject: &Subject,
        look: &WeakEntity<Self>,
        instant: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> AnyElement {
        let direct = instant || self.by_hand;
        let name = subject.single().map(|item| item.path.display().to_string());
        let name = name.unwrap_or_default();
        let mut glide = |part: &str, value: f32| {
            let key = SharedString::from(format!("quick-look-{part}-{name}"));
            kit::glide(key, value, kit::GLIDE, direct, window, cx)
        };
        let Placement { zoom, pan } = self.placement;
        let placement = Placement {
            zoom: glide("zoom", zoom),
            pan: (
                100.0 * glide("pan-x", pan.0 / 100.0),
                100.0 * glide("pan-y", pan.1 / 100.0),
            ),
        };
        let hairline = kit::ink(cx).hairline;
        let (frame, dragging, looking) = (self.frame, self.drag.is_some(), look.clone());
        div()
            .id("quick-look-picture")
            .relative()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                with(look, |look, event: &MouseDownEvent, cx| {
                    let Some(frame) = look.frame else { return };
                    if event.click_count == 2 {
                        look.by_hand = false;
                        look.placement = frame.toggled(look.placement, event.position);
                    } else if look.placement.zoom > 1.0 {
                        look.drag = Some(event.position);
                    }
                    cx.notify();
                }),
            )
            .on_scroll_wheel(with(look, |look, event: &ScrollWheelEvent, cx| {
                let (turn, by_hand) = match event.delta {
                    ScrollDelta::Pixels(delta) => (f32::from(delta.y) * 0.012, true),
                    ScrollDelta::PreciseLines(delta) => (delta.y * 0.14, true),
                    ScrollDelta::Lines(delta) => (delta.y * 0.14, false),
                };
                look.by_hand = by_hand;
                look.zoom(turn.clamp(-0.4, 0.4).exp(), Some(event.position), cx);
            }))
            .on_pinch(with(look, |look, event: &PinchEvent, cx| {
                look.by_hand = true;
                look.zoom((1.0 + event.delta).max(0.5), Some(event.position), cx);
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let Some(frame) = frame.map(|frame| Frame { bounds, ..frame }) else {
                            return;
                        };
                        let radius = rem_px_abs(kit::CARD_RADIUS, window);
                        paint_picture(window, &texture, frame, placement, radius, hairline);
                        if dragging {
                            follow_drag(&looking, window);
                        }
                    },
                )
                // Over the outline of the panel, which would show as a pale frame around it.
                .absolute()
                .top_0()
                .left(px(-1.0))
                .right(px(-1.0))
                .bottom(px(-1.0)),
            )
            .into_any_element()
    }

    /// Zooms around `pointer`, or around the middle.
    fn zoom(&mut self, factor: f32, pointer: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame {
            let pointer = pointer.unwrap_or_else(|| frame.bounds.center());
            self.placement = frame.zoomed(self.placement, factor, pointer);
            cx.notify();
        }
    }
}

/// An event of the picture, handed to the panel that shows it.
fn with<E>(
    look: &WeakEntity<QuickLook>,
    act: impl Fn(&mut QuickLook, &E, &mut Context<QuickLook>) + 'static,
) -> impl Fn(&E, &mut Window, &mut gpui::App) + 'static {
    let look = look.clone();
    move |event, _, cx| {
        cx.stop_propagation();
        let _ = look.update(cx, |look, cx| act(look, event, cx));
    }
}

/// While the button is held, the picture follows the pointer wherever it goes.
fn follow_drag(look: &WeakEntity<QuickLook>, window: &mut Window) {
    let moving = look.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.capture() {
            let _ = moving.update(cx, |look, cx| {
                if let Some((frame, from)) = look.frame.zip(look.drag) {
                    look.by_hand = true;
                    look.placement = frame.moved(look.placement, event.position - from);
                    look.drag = Some(event.position);
                    cx.notify();
                }
            });
        }
    });
    let released = look.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.capture() {
            let _ = released.update(cx, |look, cx| {
                look.drag = None;
                cx.notify();
            });
        }
    });
}

/// The picture inside its frame, under the outline of the panel. Only what reaches the
/// bottom corners of the panel is rounded like them.
fn paint_picture(
    window: &mut Window,
    texture: &Arc<RenderImage>,
    frame: Frame,
    placement: Placement,
    radius: Pixels,
    hairline: Hsla,
) {
    let (bounds, picture) = (frame.bounds, frame.picture(placement));
    let seen = bounds.intersect(&picture);
    let slack = px(1.0);
    let corner = |reaches: bool| {
        if reaches && seen.bottom() > bounds.bottom() - slack {
            radius
        } else {
            px(0.0)
        }
    };
    let corners = Corners {
        bottom_left: corner(seen.left() < bounds.left() + slack),
        bottom_right: corner(seen.right() > bounds.right() - slack),
        ..Default::default()
    };
    let _ = window.paint_image_with_corner_smoothing(
        bounds,
        picture,
        corners,
        0.6,
        texture.clone(),
        0,
        false,
    );
    let outline = gpui::quad(
        bounds,
        Corners {
            bottom_left: radius,
            bottom_right: radius,
            ..Default::default()
        },
        gpui::transparent_black(),
        Edges {
            top: px(0.0),
            ..Edges::all(px(1.0))
        },
        hairline,
        gpui::BorderStyle::default(),
    );
    window.paint_layer(bounds, |window| {
        window.paint_quad_with_corner_smoothing(outline, 0.6);
    });
}

/// The item as its folder shows it, large; a few of them for a larger selection.
fn emblem(
    app: &mut App,
    subject: &Subject,
    cover: Option<Arc<RenderImage>>,
    ink: Ink,
) -> AnyElement {
    match (cover, subject.single()) {
        (Some(cover), _) => fitted_art(cover, (ICON, ICON), ink.hairline),
        (None, Some(item)) => app.preview_icon(item, ICON, ink),
        (None, None) => app.preview_stack(subject, ICON, ink),
    }
}

/// Large icon at the left, name and what is known at the right.
fn card(
    app: &mut App,
    subject: &Subject,
    cover: Option<Arc<RenderImage>>,
    locked: bool,
    ink: Ink,
) -> AnyElement {
    let title = subject.title();
    let (subtitle, facts) = if locked {
        let hint = rust_i18n::t!("vault_locked_subtitle").into_owned();
        (hint, Vec::new())
    } else {
        let mut facts = subject
            .single()
            .map(|item| app.preview_facts(item))
            .unwrap_or_default();
        let place = rust_i18n::t!("inspector_location");
        facts.retain(|(label, _)| *label != place);
        let is_sound = subject
            .single()
            .is_some_and(|item| is_audio_ext(item.extension()));
        if is_sound && facts.len() > 4 {
            // Who sings, and for how long, says more than the dates of the file.
            let dates = ["inspector_created", "inspector_modified_label"];
            let dates = dates.map(|key| rust_i18n::t!(key));
            facts.sort_by_key(|(label, _)| dates.iter().any(|date| date == label));
        }
        facts.truncate(4);
        (app.preview_subtitle(subject), facts)
    };
    let problem = app.preview_problem().filter(|_| !locked);
    let line = |text: String| {
        div()
            .line_height(rem_px(18.0))
            .text_color(ink.muted)
            .child(text)
    };
    let known = v_flex()
        .flex_1()
        .min_w(px(0.0))
        .child(
            div()
                .text_size(rem_px(20.0))
                .line_height(rem_px(25.0))
                .font_weight(FontWeight::SEMIBOLD)
                .line_clamp(2)
                .child(title),
        )
        .child(line(subtitle).mt(rem_px(3.0)))
        .children(problem.map(line))
        .when(!facts.is_empty(), |known| {
            known.child(fact_rows(facts, false, ink).mt(rem_px(10.0)))
        });
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            h_flex()
                .w_full()
                .max_w(rem_px(CARD.0))
                .px(rem_px(CARD_SIDE))
                .gap(rem_px(28.0))
                .child(
                    div()
                        .flex_none()
                        .size(rem_px(ICON))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(emblem(app, subject, cover, ink)),
                )
                .child(known),
        )
        .into_any_element()
}

/// What a frame counts for in the motion. A late one counts for little, but it always counts:
/// the shared spring takes a long gap for a pause, and the panel would never open on a
/// machine that struggles.
fn counted(since: Duration) -> Duration {
    since.min(Duration::from_millis(100))
}

/// Paint transform of the whole panel that lays `art`, a part of it, over the item when
/// `open` is 0 and leaves the panel where it is when `open` is 1.
fn flight(
    open: f32,
    item: Bounds<Pixels>,
    panel: Bounds<Pixels>,
    art: Bounds<Pixels>,
) -> (f32, Point<Pixels>) {
    let start = (item.size.width / art.size.width).min(item.size.height / art.size.height);
    let scale = start + (1.0 - start) * open;
    let centre = item.center() + (art.center() - item.center()) * open;
    // The panel is scaled around its own middle, which moves its parts too.
    let shift = (art.center() - panel.center()) * scale;
    (scale, centre - panel.center() - shift)
}

/// A rectangle worth flying to: a real one, whose middle is inside its pane.
fn in_sight(rect: Bounds<Pixels>, pane: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let real = rect.size.width > px(1.0) && rect.size.height > px(1.0);
    (real && pane.contains(&rect.center())).then_some(rect)
}

/// Name of the application that opens this file, where the system can tell.
fn default_app(path: &Path) -> Option<String> {
    #[cfg(target_os = "windows")]
    return crate::shell_thumb::default_app(path);
    #[cfg(target_os = "linux")]
    return atlas_core::fs::desktop_apps::apps_for_file(path)
        .into_iter()
        .next()
        .map(|app| app.name);
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = path;
        None
    }
}

impl App {
    /// The open Quick Look, or the one on its way back.
    pub(crate) fn render_quick_look(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.quick_look_open && self.quick_look.is_none() {
            let item = self.selected_item_rect(self.state.focused_tile);
            let app = cx.entity();
            self.quick_look = Some(cx.new(|cx| QuickLook::new(&app, item, window, cx)));
        }
        self.quick_look.clone().map(IntoElement::into_any_element)
    }

    fn open_from_quick_look(&mut self) {
        self.process_actions([Action::OpenCursor]);
        self.quick_look_open = false;
    }

    /// An arrow key, while Quick Look is open, goes to the view behind. Says whether it did.
    pub(crate) fn quick_look_step(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        use crate::ui::overlay_focus::OverlayClaim;
        if !matches!(self.active_claim(), Some(OverlayClaim::QuickLook)) {
            return false;
        }
        let tile = self.state.focused_tile;
        // Sideways, a list of rows would leave the folder or fold it.
        let rows = self
            .tab_data_for(tile)
            .is_some_and(|tab| matches!(tab.view_mode, ViewMode::Details | ViewMode::Tree));
        match key {
            "up" => self.nav_up(false, false),
            "down" => self.nav_down(false, false),
            "left" if rows => self.nav_up(false, false),
            "right" if rows => self.nav_down(false, false),
            "left" => self.nav_left(false, false),
            "right" => self.nav_right(false, false),
            _ => return false,
        }
        self.notify_pane(tile, cx);
        cx.notify();
        true
    }

    /// Every other key: Quick Look owns the keyboard, except for the usual shortcuts.
    pub(crate) fn handle_quick_look_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        let toggles = self.is_command_shortcut("view.quick-look", &event.keystroke);
        let look = self.quick_look.clone();
        let zoom = |factor: Option<f32>, cx: &mut Context<Self>| {
            if let Some(look) = &look {
                look.update(cx, |look, cx| {
                    look.by_hand = false;
                    match factor {
                        Some(factor) => look.zoom(factor, None, cx),
                        None => look.placement = Placement::FIT,
                    }
                    cx.notify();
                });
            }
        };
        match event.keystroke.key.as_str() {
            // Holding Space must not make it blink.
            _ if event.is_held && !modifiers.modified() => {}
            "space" | "escape" => self.quick_look_open = false,
            _ if toggles => self.quick_look_open = false,
            "enter" if !modifiers.modified() => self.open_from_quick_look(),
            "+" | "=" => zoom(Some(1.25), cx),
            "-" => zoom(Some(0.8), cx),
            "0" => zoom(None, cx),
            _ if modifiers.control || modifiers.alt || modifiers.platform => {
                return self.handle_command_shortcut_key(event);
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// Where the view draws the picture or the icon of the selected item, in the window.
    /// `None` when it is scrolled out of sight or the view has not been drawn yet.
    pub(crate) fn selected_item_rect(&self, tile: TileId) -> Option<Bounds<Pixels>> {
        let zoom = self.state.settings.global_zoom;
        let data = self.tab_data_for(tile)?;
        let tab = self.state.tab_states.get(&tile)?;
        let columns = &tab.miller;
        let selection = match data.view_mode {
            ViewMode::Miller => &columns.columns.get(columns.focused)?.selection,
            _ => &tab.selection,
        };
        let cursor = selection.keyboard_cursor;
        let cursor = cursor.filter(|cursor| selection.selected.contains(cursor));
        let index = cursor.or_else(|| selection.selected.iter().min().copied())?;
        let place = |visible: &[usize]| visible.iter().position(|cell| *cell == index);
        let in_row = |row: Bounds<Pixels>, (x, edge): (f32, f32)| {
            let middle = row.origin.x + px((x + edge * 0.5) * zoom);
            let edge = px(edge * zoom);
            Bounds::centered_at(point(middle, row.center().y), size(edge, edge))
        };
        match data.view_mode {
            ViewMode::Grid => {
                let hit = self.grid_hit.get(&tile)?;
                let cell = hit.cell_bounds(place(&hit.visible)?);
                in_sight(self.grid_art(cell, index, tab, zoom), hit.bounds)
            }
            ViewMode::List => {
                let hit = self.list_hit.get(&tile)?;
                let cell = hit.cell_bounds(place(&hit.visible)?);
                in_sight(in_row(cell, LIST_ICON), hit.bounds)
            }
            ViewMode::Details => {
                let hit = self.details_hit.get(&tile)?;
                let row = hit.row_bounds(place(&hit.visible)?);
                in_sight(in_row(row, (ICON_X, TABLE_ICON)), hit.bounds)
            }
            ViewMode::Miller => {
                let rows = self.miller_row_rects.borrow();
                let rows = rows.get(&(tile, columns.focused))?;
                let (_, row) = rows.iter().find(|(row, _)| *row == index)?;
                in_sight(in_row(*row, COLUMN_ICON), *row)
            }
            ViewMode::Tree => {
                let depth = tab.visible_tree_rows_snapshot().get(index)?.1;
                let rows = self.row_rects.borrow();
                let (_, row) = rows.get(&tile)?.iter().find(|(row, _)| *row == index)?;
                let (x, edge) = TREE_ICON;
                let pane = *self.pane_view_bounds.get(&tile)?;
                in_sight(in_row(*row, (x + TREE_INDENT * depth as f32, edge)), pane)
            }
        }
    }

    /// Picture or icon of a card of the grid, as `views/grid_dg.rs` places it.
    fn grid_art(
        &self,
        cell: Bounds<Pixels>,
        index: usize,
        tab: &atlas_model::tab::TabState,
        zoom: f32,
    ) -> Bounds<Pixels> {
        let details = if cell.size.height > px(132.0 * zoom) {
            16.0
        } else {
            0.0
        };
        let tile = Bounds::new(
            cell.origin + point(px(6.0 * zoom), px(6.0 * zoom)),
            size(
                cell.size.width - px(12.0 * zoom),
                cell.size.height - px((53.0 + details) * zoom),
            ),
        );
        let (width, height) = (f32::from(tile.size.width), f32::from(tile.size.height));
        let path = tab.entries.get(index).map(|entry| entry.path());
        let (width, height) = match path.and_then(|path| self.grid_thumbnail(&path)) {
            Some(texture) => {
                let margin = 2.0 * (height * 0.08).max(3.0 * zoom);
                let (w, h) = crate::ui::preview_content::texture_size(&texture);
                thumbnail_size(w, h, width - margin, height - margin)
            }
            None => {
                let edge = (width * 0.62).min(height * 0.82);
                (edge, edge)
            }
        };
        Bounds::centered_at(tile.center(), size(px(width), px(height)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn an_item_out_of_sight_has_no_rectangle_to_fly_to() {
        let pane = rect(200.0, 44.0, 800.0, 600.0);
        let icon = rect(210.0, 100.0, 16.0, 16.0);
        assert_eq!(in_sight(icon, pane), Some(icon));
        // Scrolled away, under the header, or never laid out: the panel fades in place.
        assert_eq!(in_sight(rect(210.0, 900.0, 16.0, 16.0), pane), None);
        assert_eq!(in_sight(rect(210.0, 20.0, 16.0, 16.0), pane), None);
        assert_eq!(in_sight(rect(210.0, 100.0, 16.0, 0.0), pane), None);
        assert_eq!(in_sight(icon, Bounds::default()), None);
    }

    #[test]
    fn a_struggling_machine_still_opens_the_panel() {
        let mut clock = Instant::now();
        let mut open = RetainedSpring::new(0.0, clock);
        let mut last = (0.0, true);
        for _ in 0..12 {
            clock += counted(Duration::from_millis(400));
            last = open.sample_with_precision(1.0, false, clock, kit::SHEET.config(), 0.001);
        }
        assert_eq!(last, (1.0, false));
    }

    #[test]
    fn the_panel_leaves_from_the_item_and_lands_in_its_place() {
        let item = rect(100.0, 500.0, 96.0, 64.0);
        let panel = rect(300.0, 100.0, 960.0, 680.0);
        let art = rect(300.0, 140.0, 960.0, 640.0);
        // Where the transform draws a point of the panel.
        let drawn = |open: f32, at: Point<Pixels>| {
            let (scale, offset) = flight(open, item, panel, art);
            panel.center() + offset + (at - panel.center()) * scale
        };
        let near = |a: Point<Pixels>, b: Point<Pixels>| {
            assert!((a.x - b.x).abs() < px(0.01) && (a.y - b.y).abs() < px(0.01));
        };
        near(drawn(0.0, art.origin), item.origin);
        near(drawn(0.0, art.bottom_right()), item.bottom_right());
        near(drawn(1.0, panel.origin), panel.origin);
        near(drawn(1.0, panel.bottom_right()), panel.bottom_right());
    }
}
