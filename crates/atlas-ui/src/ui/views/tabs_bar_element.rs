//! Tab strip of a pane, shown once it holds several tabs: one track, equal tabs, and
//! a raised pill that slides under the active one (1 layout node).

use crate::app::App;
use crate::input::action::Action;
use crate::ui::dg::motion::RetainedSpring;
use crate::ui::drag_hover::{DragHoverCommand, DragHoverId, DragHoverKind, DragHoverTarget};
use crate::ui::icons::AtlasIcon;
use crate::ui::kit::{self, Ink, GLIDE};
use crate::ui::motion::Spring;
use crate::ui::surface::{
    chrome_ui_font, hit_first, line_width, paint_rounded, paint_svg_icon, shape_text_truncated,
    text_origin_y, track_hover, Slot,
};
use atlas_model::pane::TabId;
use gpui::ColorExt as _;
use gpui::{
    point, px, App as GpuiApp, Bounds, ContentMask, Corners, DispatchPhase, Element, ElementId,
    GlobalElementId, Hitbox, InspectorElementId, IntoElement, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ShapedLine, SharedString, Style,
    TextAlign, WeakEntity, Window,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use std::{cell::RefCell, rc::Rc};

/// Track plus the gap under it, at 100 % zoom.
pub(crate) const STRIP_HEIGHT: f32 = 36.0;
const TRACK_HEIGHT: f32 = 28.0;
const SIDE: f32 = 10.0;
/// Under this width a tab waits out of sight, nearest the active one first shown.
const TAB_MIN: f32 = 100.0;
/// The chevron at an end of the track that hides tabs.
const MORE: f32 = 20.0;
/// Room kept on both sides of a label, so it stays centred when the cross appears.
const LABEL_SIDE: f32 = 24.0;

/// Settles inside `TAB_MS`, the time a closing tab stays in the tree.
const TABS: Spring = Spring {
    omega: 42.0,
    zeta: 1.0,
};

/// Resting slots from the final compressed/visible projection, without motion.
/// Insertion uses these slots so animated neighbors cannot move the target.
#[derive(Default)]
pub(crate) struct TabDropGeometry {
    slots: Vec<(usize, Slot)>,
    count: usize,
}

impl TabDropGeometry {
    pub(crate) fn boundary_at(&self, x: f32) -> usize {
        self.slots
            .iter()
            .find(|(_, slot)| x < slot.x + slot.w * 0.5)
            .map_or(self.count, |(index, _)| *index)
    }
}

#[derive(Clone)]
pub(crate) struct TabBarItem {
    pub pane_id: TabId,
    pub label: SharedString,
    pub tag_rgb: Option<[u8; 3]>,
    pub closing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TabHit {
    Activate(usize),
    Close(usize),
    /// The nearest tab out of sight on one side.
    More(usize),
    NewTab,
}

pub(crate) struct TabsBarElement {
    app: WeakEntity<App>,
    tabs: Arc<Vec<TabBarItem>>,
    active: Option<TabId>,
    drop_geometry: Rc<RefCell<TabDropGeometry>>,
    reorder: Option<crate::ui::tab_reorder::TabReorderPreview>,
    instant: bool,
    ink: Ink,
}

struct TabGeom {
    tab: Slot,
    visible: bool,
}

/// Positions kept between frames. Every tab shares one spring, so neighbours that
/// start moving together stay edge to edge the whole way.
#[derive(Default)]
struct StripMotion {
    tabs: HashMap<TabId, [RetainedSpring; 2]>,
    track: f32,
    pill: Option<Pill>,
}

struct Pill {
    tab: TabId,
    from: (f32, f32),
    progress: RetainedSpring,
    shown: (f32, f32),
}

pub(crate) struct TabsBarPrepaint {
    labels: Vec<Option<ShapedLine>>,
    geoms: Vec<TabGeom>,
    track: Slot,
    new_btn: Slot,
    more: Vec<(Slot, AtlasIcon, TabHit)>,
    pill: Option<Slot>,
    hits: Arc<Vec<(Slot, TabHit)>>,
    hitboxes: Arc<Vec<Hitbox>>,
}

impl StripMotion {
    /// Moves `slots` (tab, resting slot) one frame towards rest. Returns true while moving.
    fn step(&mut self, slots: &mut [(TabId, &mut Slot)], track: &Slot, instant: bool) -> bool {
        let now = Instant::now();
        // A resized track is not a change worth narrating.
        let instant = instant || (self.track - track.w).abs() > 0.5;
        self.track = track.w;
        self.tabs
            .retain(|id, _| slots.iter().any(|(tab, _)| tab == id));
        let mut moving = false;
        let mut edge = track.x;
        let fresh = self.tabs.is_empty();
        for (id, slot) in slots {
            let springs = self.tabs.entry(*id).or_insert_with(|| {
                let (x, w) = if fresh { (slot.x, slot.w) } else { (edge, 0.0) };
                [RetainedSpring::new(x, now), RetainedSpring::new(w, now)]
            });
            for (spring, value) in springs.iter_mut().zip([&mut slot.x, &mut slot.w]) {
                let (at, active) = spring.sample_with_config(*value, instant, now, TABS.config());
                *value = at;
                moving |= active;
            }
            edge = slot.x + slot.w;
        }
        moving
    }

    /// The pill glides from where it was to the tab that just became active, then rides it.
    fn step_pill(&mut self, tab: TabId, slot: &Slot, instant: bool) -> ((f32, f32), bool) {
        let now = Instant::now();
        let pill = self.pill.get_or_insert_with(|| Pill {
            tab,
            from: (slot.x, slot.w),
            progress: RetainedSpring::new(1.0, now),
            shown: (slot.x, slot.w),
        });
        if pill.tab != tab {
            pill.tab = tab;
            pill.from = pill.shown;
            pill.progress = RetainedSpring::new(0.0, now);
        }
        let (t, moving) =
            pill.progress
                .sample_with_precision(1.0, instant, now, GLIDE.config(), 0.002);
        pill.shown = (
            pill.from.0 + (slot.x - pill.from.0) * t,
            pill.from.1 + (slot.w - pill.from.1) * t,
        );
        (pill.shown, moving)
    }
}

/// Tabs that fit `room`, as a run around the active one. Chevrons take their part of it.
fn visible_run(count: usize, active: usize, room: f32) -> std::ops::Range<usize> {
    let fit = |room: f32| ((room / TAB_MIN).floor() as usize).clamp(1, count.max(1));
    let fit = if fit(room) < count {
        fit(room - 2.0 * MORE)
    } else {
        count
    };
    let start = active
        .saturating_sub(fit / 2)
        .min(count.saturating_sub(fit));
    start..(start + fit).min(count)
}

fn tab_hover_targets(
    tabs: &[TabBarItem],
    geoms: &[TabGeom],
    bounds: Bounds<Pixels>,
    mask: Bounds<Pixels>,
) -> Vec<DragHoverTarget> {
    tabs.iter()
        .zip(geoms)
        .filter(|(tab, geom)| geom.visible && !tab.closing)
        .filter_map(|(tab, geom)| {
            let bounds = geom
                .tab
                .to_bounds(bounds.origin)
                .intersect(&bounds)
                .intersect(&mask);
            (bounds.size.width > px(0.0) && bounds.size.height > px(0.0)).then(|| DragHoverTarget {
                id: DragHoverId::Tab(tab.pane_id),
                bounds,
                kind: DragHoverKind::Nav,
                command: DragHoverCommand::Process(Action::FocusTab(tab.pane_id)),
                // The destination is resolved from the live tab at drop time.
                drop_command: None,
            })
        })
        .collect()
}

impl TabsBarElement {
    pub(crate) fn new(
        app: WeakEntity<App>,
        tabs: Vec<TabBarItem>,
        active: Option<TabId>,
        drop_geometry: Rc<RefCell<TabDropGeometry>>,
        reorder: Option<crate::ui::tab_reorder::TabReorderPreview>,
        instant: bool,
        ink: Ink,
    ) -> Self {
        Self {
            app,
            tabs: Arc::new(tabs),
            active,
            drop_geometry,
            reorder,
            instant,
            ink,
        }
    }
}

impl IntoElement for TabsBarElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TabsBarElement {
    type RequestLayoutState = ();
    type PrepaintState = TabsBarPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(SharedString::from("tabs-bar-surface")))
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
        crate::perf::count("tabs.bar.layout");
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = crate::ui::rem_px(STRIP_HEIGHT).into();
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
    ) -> Self::PrepaintState {
        let _perf = crate::perf::span("tabs.bar.prepaint");
        crate::perf::count("tabs.bar.prepaint");
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let (side, h) = (SIDE * zoom, TRACK_HEIGHT * zoom);
        let width = f32::from(bounds.size.width);
        let new_btn = Slot::new(width - side - h, 0.0, h, h);
        let track = Slot::new(side, 0.0, (new_btn.x - side - 6.0 * zoom).max(0.0), h);

        let active = self
            .tabs
            .iter()
            .position(|tab| Some(tab.pane_id) == self.active);
        let run = visible_run(self.tabs.len(), active.unwrap_or_default(), track.w / zoom);
        let staying = self.tabs[run.clone()]
            .iter()
            .filter(|tab| !tab.closing)
            .count()
            .max(1);
        let more_w = MORE * zoom;
        let before = Slot::new(track.x, 0.0, more_w, h);
        let after = Slot::new(track.x + track.w - more_w, 0.0, more_w, h);
        let mut more = Vec::new();
        if run.start > 0 {
            let hit = TabHit::More(run.start - 1);
            more.push((before, AtlasIcon::CaretLeft, hit));
        }
        if run.end < self.tabs.len() {
            more.push((after, AtlasIcon::CaretRight, TabHit::More(run.end)));
        }
        let start = track.x + if run.start > 0 { more_w } else { 0.0 };
        let unit = (track.w - more_w * more.len() as f32) / staying as f32;
        let mut x = start;
        let mut geoms: Vec<TabGeom> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                let visible = run.contains(&i);
                let w = if visible && !tab.closing { unit } else { 0.0 };
                let slot = Slot::new(x, 0.0, w, h);
                x += w;
                TabGeom { tab: slot, visible }
            })
            .collect();

        // Paint, drag starts, and reorder boundaries share this exact projection.
        self.drop_geometry.replace(TabDropGeometry {
            slots: geoms
                .iter()
                .enumerate()
                .filter(|(i, geom)| geom.visible && !self.tabs[*i].closing)
                .map(|(i, geom)| (i, geom.tab))
                .collect(),
            count: self.tabs.len(),
        });
        if let Some(preview) = self.reorder.as_ref().filter(|preview| !preview.copying) {
            let ids: Vec<_> = self.tabs.iter().map(|tab| tab.pane_id).collect();
            let mut x = start;
            for pane in
                crate::ui::tab_reorder::projected_order(&ids, preview.dragged, preview.boundary)
            {
                if let Some(i) = ids.iter().position(|id| *id == pane) {
                    geoms[i].tab.x = x;
                    x += geoms[i].tab.w;
                }
            }
        }

        // Labels are cut for the resting width: a moving tab only slides over them.
        let font = chrome_ui_font(window);
        let labels = self
            .tabs
            .iter()
            .zip(&geoms)
            .map(|(tab, geom)| {
                geom.visible.then(|| {
                    let color = if Some(tab.pane_id) == self.active {
                        self.ink.fg
                    } else {
                        self.ink.muted
                    };
                    let dot = if tab.tag_rgb.is_some() { 14.0 } else { 0.0 };
                    shape_text_truncated(
                        &tab.label,
                        &font,
                        px(12.5 * zoom),
                        color,
                        (unit - (2.0 * LABEL_SIDE + dot) * zoom).max(12.0 * zoom),
                        window,
                    )
                })
            })
            .collect();

        let motion = window.use_keyed_state("tab-strip-motion", cx, |_, _| StripMotion::default());
        let instant = self.instant;
        let (pill, moving) = motion.update(cx, |motion, _| {
            let mut slots: Vec<(TabId, &mut Slot)> = self
                .tabs
                .iter()
                .zip(geoms.iter_mut())
                .filter(|(_, geom)| geom.visible)
                .map(|(tab, geom)| (tab.pane_id, &mut geom.tab))
                .collect();
            let moving = motion.step(&mut slots, &track, instant);
            let Some(i) = active else {
                return (None, moving);
            };
            let ((x, w), gliding) = motion.step_pill(self.tabs[i].pane_id, &geoms[i].tab, instant);
            (Some(Slot::new(x, 0.0, w, h)), moving || gliding)
        });
        if moving {
            window.request_animation_frame();
        }

        let mut hits: Vec<(Slot, TabHit)> = Vec::with_capacity(self.tabs.len() * 2 + 1);
        for (i, geom) in geoms.iter().enumerate() {
            if geom.visible && !self.tabs[i].closing {
                hits.push((close_slot(&geom.tab, zoom), TabHit::Close(i)));
                hits.push((geom.tab, TabHit::Activate(i)));
            }
        }
        hits.extend(more.iter().map(|(slot, _, hit)| (*slot, *hit)));
        hits.push((new_btn, TabHit::NewTab));

        let mut hitboxes = vec![window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)];
        let targets = tab_hover_targets(&self.tabs, &geoms, bounds, window.content_mask().bounds);
        // During DnD the strip's parent owns the drop, so these foreground hitboxes
        // must not hide that parent's hitbox.
        if !cx.has_active_drag() {
            let buttons = more.iter().map(|(slot, ..)| *slot).chain([new_btn]);
            let controls = targets
                .iter()
                .map(|target| target.bounds)
                .chain(buttons.map(|slot| slot.to_bounds(bounds.origin).intersect(&bounds)));
            hitboxes.extend(controls.map(|control| {
                window.insert_hitbox(control, gpui::HitboxBehavior::BlockMouseExceptScroll)
            }));
        }
        if let Some(app) = self.app.upgrade() {
            app.update(cx, |this, _| {
                // Replace this strip's projection: hidden/closing tabs must not
                // keep old drop rectangles while the other panes remain cached.
                this.pending_drag_hover_targets.retain(|target| {
                    !matches!(target.id, DragHoverId::Tab(id) if self.tabs.iter().any(|tab| tab.pane_id == id))
                });
                for target in targets {
                    this.register_drag_hover_target(target);
                }
            });
        }

        TabsBarPrepaint {
            labels,
            geoms,
            track,
            new_btn,
            more,
            pill,
            hits: Arc::new(hits),
            hitboxes: Arc::new(hitboxes),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _style: &mut (),
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) {
        let _perf = crate::perf::span("tabs.bar.paint");
        crate::perf::count("tabs.bar.paint");
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let origin = bounds.origin;
        let ink = self.ink;
        let inset = 2.0 * zoom;
        let radius = 8.0 * zoom;
        let hovered = track_hover(
            "tab-strip-hover".into(),
            prepaint.hitboxes.clone(),
            origin,
            prepaint.hits.clone(),
            window,
            cx,
        );
        let hovered_tab = match hovered {
            Some(TabHit::Activate(i) | TabHit::Close(i)) => Some(i),
            _ => None,
        };
        let active = self
            .tabs
            .iter()
            .position(|tab| Some(tab.pane_id) == self.active);

        paint_rounded(window, prepaint.track.to_bounds(origin), radius, ink.fill);
        let inner = |slot: &Slot| {
            Slot::new(
                slot.x + inset,
                slot.y + inset,
                (slot.w - 2.0 * inset).max(0.0),
                slot.h - 2.0 * inset,
            )
            .to_bounds(origin)
        };
        if let Some(i) = hovered_tab.filter(|i| Some(*i) != active) {
            paint_rounded(
                window,
                inner(&prepaint.geoms[i].tab),
                radius - inset,
                ink.hover,
            );
        }
        // A hairline separates two resting tabs; the pill and the hover already do.
        for (i, geom) in prepaint.geoms.iter().enumerate().skip(1) {
            let quiet = |i: usize| Some(i) != active && Some(i) != hovered_tab;
            if geom.visible && prepaint.geoms[i - 1].visible && quiet(i) && quiet(i - 1) {
                let line = Slot::new(geom.tab.x, 7.0 * zoom, 1.0, geom.tab.h - 14.0 * zoom);
                paint_rounded(window, line.to_bounds(origin), 0.0, ink.hairline);
            }
        }
        if let Some(pill) = &prepaint.pill {
            let bounds = inner(pill);
            window.paint_drop_shadows(
                bounds,
                Corners::all(px(radius - inset)),
                &kit::pill_shadow(ink.dark),
            );
            paint_rounded(window, bounds, radius - inset, ink.raised);
        }

        for (i, tab) in self.tabs.iter().enumerate() {
            let geom = &prepaint.geoms[i];
            let Some(line) = prepaint.labels[i].as_ref().filter(|_| geom.tab.w > 1.0) else {
                continue;
            };
            let mask = ContentMask {
                bounds: geom.tab.to_bounds(origin).intersect(&bounds),
                ..Default::default()
            };
            window.with_content_mask(Some(mask), |window| {
                let dot = if tab.tag_rgb.is_some() {
                    14.0 * zoom
                } else {
                    0.0
                };
                let left = geom.tab.x + (geom.tab.w - line_width(line) - dot) * 0.5;
                if let Some([r, g, b]) = tab.tag_rgb {
                    let d = 8.0 * zoom;
                    let color = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
                    paint_rounded(
                        window,
                        Slot::new(left, (geom.tab.h - d) * 0.5, d, d).to_bounds(origin),
                        d * 0.5,
                        gpui::rgb_to_hsla(gpui::rgb(color)),
                    );
                }
                let _ = line.paint(
                    origin + point(px(left + dot), px(text_origin_y(0.0, zoom))),
                    px(geom.tab.h),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if hovered_tab == Some(i) {
                    let close = close_slot(&geom.tab, zoom);
                    let over = hovered == Some(TabHit::Close(i));
                    paint_rounded(
                        window,
                        close.to_bounds(origin),
                        5.0 * zoom,
                        if over { ink.pressed } else { ink.hover },
                    );
                    paint_glyph(window, cx, origin, &close, AtlasIcon::X, 9.0 * zoom, ink.fg);
                }
            });
        }

        for (slot, glyph, hit) in &prepaint.more {
            let color = if hovered == Some(*hit) {
                ink.fg
            } else {
                ink.muted
            };
            paint_glyph(window, cx, origin, slot, *glyph, 10.0 * zoom, color);
        }
        if hovered == Some(TabHit::NewTab) {
            paint_rounded(
                window,
                prepaint.new_btn.to_bounds(origin),
                7.0 * zoom,
                ink.hover,
            );
        }
        paint_glyph(
            window,
            cx,
            origin,
            &prepaint.new_btn,
            AtlasIcon::Plus,
            13.0 * zoom,
            ink.fg.opacity(0.75),
        );

        let Some(app) = self.app.upgrade() else {
            return;
        };
        let press = window.use_keyed_state("tab-drag-press", cx, |_, _| {
            None::<(gpui::Point<Pixels>, TabId, gpui::Point<Pixels>)>
        });
        let active_for_new = self.active;
        let hit_view = app.clone();
        let tabs = self.tabs.clone();
        let hits = prepaint.hits.clone();
        let hitboxes = prepaint.hitboxes.clone();
        let slots: Vec<Slot> = prepaint.geoms.iter().map(|geom| geom.tab).collect();
        let down_press = press.clone();
        window.on_mouse_event::<MouseDownEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || !matches!(ev.button, MouseButton::Left | MouseButton::Middle)
                || !bounds.contains(&ev.position)
                || !hitboxes.iter().any(|hitbox| hitbox.is_hovered(window))
            {
                return;
            }
            let at = ev.position - bounds.origin;
            let Some(hit) = hit_first(&hits, f32::from(at.x), f32::from(at.y)) else {
                return;
            };
            let action = match hit {
                TabHit::Activate(i) if ev.button == MouseButton::Middle => {
                    Action::CloseTab(tabs[i].pane_id)
                }
                TabHit::Close(i) => Action::CloseTab(tabs[i].pane_id),
                // The tab answers the press itself; the same press may still become a drag.
                TabHit::Activate(i) => {
                    let tab_origin = origin + point(px(slots[i].x), px(slots[i].y));
                    down_press.update(cx, |press, _| {
                        *press = Some((ev.position, tabs[i].pane_id, tab_origin));
                    });
                    Action::FocusTab(tabs[i].pane_id)
                }
                TabHit::More(i) => Action::FocusTab(tabs[i].pane_id),
                TabHit::NewTab => match active_for_new {
                    Some(anchor) => Action::NewTab(anchor),
                    None => return,
                },
            };
            hit_view.update(cx, |this, cx| {
                this.process_actions(vec![action]);
                cx.notify();
            });
            cx.stop_propagation();
        });
        let move_press = press.clone();
        let drag_view = app;
        window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let pending = move_press.update(cx, |press, _| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    *press = None;
                    return None;
                }
                // A deliberate move, not click jitter, starts a tab drag.
                press.take_if(|(at, _, _)| (ev.position - *at).magnitude() > 6.0)
            });
            if cx.has_active_drag() {
                return;
            }
            let Some((_, pane, tab_origin)) = pending else {
                return;
            };
            let payload = drag_view.update(cx, |this, cx| {
                if this.tab_closing.contains_key(&pane) || this.pane_closing.contains_key(&pane) {
                    tracing::debug!(pane = pane.0, "dnd tab start blocked by close");
                    return None;
                }
                if !window.modifiers().control {
                    this.animate_pane_drag(pane, true);
                }
                this.state.dragging_pane = Some(pane);
                this.state.drag_pending = false;
                let content = this.get_or_make_file_panel(pane, cx).into();
                let container = this.state.find_tabs_container(pane);
                let size = this
                    .pane_view_bounds
                    .get(&pane)
                    .map(|b| b.size)
                    .or_else(|| {
                        active_for_new.and_then(|a| this.pane_view_bounds.get(&a).map(|b| b.size))
                    })
                    .or_else(|| {
                        container.and_then(|c| this.pane_layout_bounds.get(&c).map(|b| b.size))
                    })
                    .or_else(|| {
                        active_for_new.and_then(|a| this.pane_layout_bounds.get(&a).map(|b| b.size))
                    })
                    .or_else(|| this.pane_layout_bounds.get(&pane).map(|b| b.size))
                    .or_else(|| {
                        this.pane_view_bounds
                            .get(&this.state.focused_tile)
                            .map(|b| b.size)
                    });
                cx.notify();
                Some(crate::ui::dock::drag::TabDrag {
                    pane_id: pane,
                    content,
                    size,
                })
            });
            let Some(payload) = payload else {
                return;
            };
            let view = crate::ui::dock::drag::tab_drag_entity(
                pane,
                payload.content.clone(),
                payload.size,
                cx,
            );
            cx.start_drag(gpui::AnyDrag::new(payload, view).offset(ev.position - tab_origin));
            tracing::debug!(pane = pane.0, "dnd tab started");
            window.refresh();
            cx.stop_propagation();
        });
        window.on_mouse_event::<MouseUpEvent>(move |ev, _, _, cx| {
            if ev.button == MouseButton::Left {
                press.update(cx, |press, _| *press = None);
            }
        });
    }
}

fn close_slot(tab: &Slot, zoom: f32) -> Slot {
    let size = 16.0 * zoom;
    Slot::new(tab.x + 6.0 * zoom, (tab.h - size) * 0.5, size, size)
}

fn paint_glyph(
    window: &mut Window,
    cx: &mut GpuiApp,
    origin: gpui::Point<Pixels>,
    slot: &Slot,
    glyph: AtlasIcon,
    size: f32,
    color: gpui::Hsla,
) {
    let slot = Slot::new(
        slot.x + (slot.w - size) * 0.5,
        slot.y + (slot.h - size) * 0.5,
        size,
        size,
    );
    paint_svg_icon(window, cx, slot.to_bounds(origin), glyph.path(), color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn hover_targets_follow_painted_tabs_and_exclude_hidden_closing_and_clipped_tabs() {
        use atlas_model::layout_tree::TileId;

        let tabs: Vec<_> = (1..=5)
            .map(|id| TabBarItem {
                pane_id: TileId(id),
                label: SharedString::default(),
                tag_rgb: None,
                closing: id == 3,
            })
            .collect();
        let geom = |x, w, visible| TabGeom {
            tab: Slot::new(x, 4.0, w, 26.0),
            visible,
        };
        // Final animated slots in a moved pane, with an ancestor clipping both
        // edges. These exact rectangles also protect tabs from native caption
        // dragging and give them priority over the root split zones.
        let geoms = vec![
            geom(20.0, 90.0, true),
            geom(10.0, 70.0, false),
            geom(60.0, 60.0, true),
            geom(160.0, 40.0, true),
            geom(120.0, 80.0, true),
        ];
        let bounds = Bounds::new(point(px(400.0), px(120.0)), size(px(200.0), px(34.0)));
        let mask = Bounds::new(point(px(450.0), px(120.0)), size(px(100.0), px(34.0)));
        let targets = tab_hover_targets(&tabs, &geoms, bounds, mask);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].id, DragHoverId::Tab(TileId(1)));
        assert_eq!(
            targets[0].bounds,
            Bounds::new(point(px(450.0), px(124.0)), size(px(60.0), px(26.0)))
        );
        assert_eq!(targets[1].id, DragHoverId::Tab(TileId(5)));
        assert_eq!(
            targets[1].bounds,
            Bounds::new(point(px(520.0), px(124.0)), size(px(30.0), px(26.0)))
        );
        assert!(matches!(
            targets[1].command,
            DragHoverCommand::Process(Action::FocusTab(TileId(5)))
        ));
        assert!(targets.iter().all(|target| target.drop_command.is_none()));
    }

    #[test]
    fn drop_boundaries_use_compressed_slots_and_preserve_hidden_tab_indices() {
        // A narrow pane paints only children 0 and 3, each compressed to 60 px.
        // Reordering must return tree indices, rather than natural-width slots
        // or indices in the visible subset.
        let geometry = TabDropGeometry {
            count: 4,
            slots: vec![
                (0, Slot::new(8.0, 0.0, 60.0, 26.0)),
                (3, Slot::new(74.0, 0.0, 60.0, 26.0)),
            ],
        };
        assert_eq!(geometry.boundary_at(20.0), 0);
        assert_eq!(geometry.boundary_at(80.0), 3);
        assert_eq!(geometry.boundary_at(120.0), 4);
    }

    #[test]
    fn crowded_strips_keep_a_run_of_tabs_around_the_active_one() {
        let four = TAB_MIN * 4.0 + 2.0 * MORE;
        assert_eq!(visible_run(3, 0, 800.0), 0..3);
        assert_eq!(visible_run(10, 5, four), 3..7);
        assert_eq!(visible_run(10, 9, four), 6..10);
        assert_eq!(visible_run(4, 2, 10.0), 2..3);
        // Exactly enough room, and not a pixel for chevrons nobody needs.
        assert_eq!(visible_run(4, 2, TAB_MIN * 4.0), 0..4);
    }

    #[test]
    fn neighbours_stay_edge_to_edge_while_a_new_tab_opens() {
        use atlas_model::layout_tree::TileId;
        let track = Slot::new(10.0, 0.0, 300.0, 28.0);
        let mut motion = StripMotion::default();
        let mut one = Slot::new(10.0, 0.0, 300.0, 28.0);
        motion.step(&mut [(TileId(1), &mut one)], &track, false);
        assert_eq!(one.w, 300.0);
        for _ in 0..12 {
            let mut one = Slot::new(10.0, 0.0, 150.0, 28.0);
            let mut two = Slot::new(160.0, 0.0, 150.0, 28.0);
            motion.step(
                &mut [(TileId(1), &mut one), (TileId(2), &mut two)],
                &track,
                false,
            );
            assert!((one.x + one.w - two.x).abs() < 0.5, "{one:?} {two:?}");
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }
}
