//! The space map: one disc per entry of a folder, its area standing for its size. A single
//! element paints them all, and springs carry each disc from one state to the next.
use super::{
    child_towards,
    packing::{self, Circle},
    CleanupPanel,
};
use crate::ui::{
    dg::motion::RetainedSpring,
    file_icons::FileIcon,
    icons::AtlasIcon,
    kit::{self, Ink},
    surface::{
        chrome_ui_font, paint_rounded, paint_theme_icon, shape_name, shape_text_truncated, Slot,
    },
};
use gpui::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Instant,
};

/// Smallest discs that carry a name, then an icon, before the interface zoom.
const NAME_FROM: f32 = 44.0;
const ICON_FROM: f32 = 20.0;
const NAME_LINE: f32 = 17.0;
const SIZE_LINE: f32 = 16.0;

#[derive(Clone, PartialEq)]
pub(super) struct Node {
    /// Empty for the disc of the small entries.
    pub path: PathBuf,
    pub name: SharedString,
    pub size: SharedString,
    pub share: SharedString,
    pub bytes: u64,
    pub directory: bool,
}

type Icons = Arc<Vec<Option<FileIcon>>>;

/// A folder laid out in the map.
#[derive(Clone, Default)]
struct Scene {
    root: PathBuf,
    nodes: Arc<Vec<Node>>,
    icons: Icons,
    circles: Vec<Circle>,
    /// Name and size of the discs large enough, in the order of `circles`.
    labels: Vec<Option<[ShapedLine; 2]>>,
}

/// Springs of one disc. The place and the radius follow the layout; `lift` is the disc
/// under the pointer, `shown` its arrival.
struct Disc {
    x: RetainedSpring,
    y: RetainedSpring,
    radius: RetainedSpring,
    lift: RetainedSpring,
    shown: RetainedSpring,
}

/// The camera between a folder and another inside it: the disc of the inner one grows
/// until it is the whole map, or shrinks back to its place among the others.
struct Travel {
    left: Scene,
    disc: Circle,
    inwards: bool,
    /// 0 when the outer folder is at rest, 1 when the inner one is.
    depth: RetainedSpring,
}

impl Travel {
    fn between(left: Scene, now: &Scene) -> Option<Self> {
        let inwards = now.root.starts_with(&left.root);
        let (outer, inner) = if inwards { (&left, now) } else { (now, &left) };
        let path = child_towards(&outer.root, &inner.root)?;
        let disc_of = |path: &Path| {
            let found = |circle: &&Circle| outer.nodes[circle.index].path == path;
            outer.circles.iter().find(found).copied()
        };
        // A folder too small for a disc of its own is somewhere in the last one.
        let disc = disc_of(&path).or_else(|| disc_of(Path::new("")))?;
        let depth = RetainedSpring::new(if inwards { 0.0 } else { 1.0 }, Instant::now());
        Some(Self {
            left,
            disc,
            inwards,
            depth,
        })
    }

    /// How the outer and the inner folder are seen at `depth`.
    fn views(&self, depth: f32, room: Size<Pixels>) -> (View, View) {
        let (w, h) = (f32::from(room.width), f32::from(room.height));
        let place = (self.disc.x, self.disc.y);
        let middle = (w * 0.5, h * 0.5);
        let to = (
            place.0 + (middle.0 - place.0) * depth,
            place.1 + (middle.1 - place.1) * depth,
        );
        let radius = self.disc.radius.max(1.0);
        let covers = w.hypot(h) * 0.5 / radius;
        let fits = 1.8 * radius / w.max(h).max(1.0);
        let outer = View {
            scale: covers.powf(depth),
            from: place,
            to,
            discs: 1.0 - between(depth, 0.0, 0.7),
            labels: 1.0 - between(depth, 0.0, 0.3),
        };
        let inner = View {
            scale: fits.powf(1.0 - depth),
            from: middle,
            to,
            discs: between(depth, 0.1, 0.7),
            labels: between(depth, 0.6, 1.0),
        };
        (outer, inner)
    }
}

/// 0 below `from`, 1 above `to`, smooth in the middle.
fn between(value: f32, from: f32, to: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A scene as the camera sees it: `from` lands on `to`, magnified by `scale`.
#[derive(Clone, Copy)]
struct View {
    scale: f32,
    from: (f32, f32),
    to: (f32, f32),
    discs: f32,
    labels: f32,
}

impl View {
    const REST: Self = Self {
        scale: 1.0,
        from: (0.0, 0.0),
        to: (0.0, 0.0),
        discs: 1.0,
        labels: 1.0,
    };

    fn see(&self, circle: Circle) -> Circle {
        Circle {
            x: self.to.0 + (circle.x - self.from.0) * self.scale,
            y: self.to.1 + (circle.y - self.from.1) * self.scale,
            radius: circle.radius * self.scale,
            index: circle.index,
        }
    }
}

#[derive(PartialEq)]
struct Key {
    revision: u64,
    size: Size<Pixels>,
    zoom: f32,
    font: Font,
    ink: [Hsla; 2],
}

#[derive(Default)]
pub(super) struct Cache {
    key: Option<Key>,
    scene: Scene,
    travel: Option<Travel>,
    discs: HashMap<PathBuf, Disc>,
    /// New discs fade in, unless the camera or a resized window brings them all.
    arrive: bool,
    /// Discs as painted: what the pointer falls on.
    drawn: Vec<Circle>,
    inside: bool,
    pub(super) rebuilds: u64,
    pub(super) bounds: Bounds<Pixels>,
}

impl Cache {
    fn hit(&self, position: Point<Pixels>) -> Option<PathBuf> {
        let x = f32::from(position.x - self.bounds.origin.x);
        let y = f32::from(position.y - self.bounds.origin.y);
        let on = |c: &&Circle| (x - c.x).hypot(y - c.y) <= c.radius;
        let disc = self.drawn.iter().find(on)?;
        Some(self.scene.nodes.get(disc.index)?.path.clone())
    }

    /// The nearest disc in a direction, for the arrow keys.
    pub(super) fn next(&self, from: Option<&Path>, dx: f32, dy: f32) -> Option<PathBuf> {
        let path = |c: &Circle| self.scene.nodes.get(c.index).map(|node| &node.path);
        let circles = || {
            let named = |c: &&Circle| path(c).is_some_and(|path| !path.as_os_str().is_empty());
            self.scene.circles.iter().filter(named)
        };
        let from = from.and_then(|from| circles().find(|c| path(c).is_some_and(|p| p == from)));
        let next = match from {
            None => circles().next(),
            Some(from) => circles()
                .filter(|c| c.index != from.index)
                .filter_map(|c| {
                    let (vx, vy) = (c.x - from.x, c.y - from.y);
                    let along = vx * dx + vy * dy;
                    let across = (vx * dy - vy * dx).abs();
                    // Must lie in the half-plane of travel; prefer straight, near targets.
                    (along > 1.0).then_some((along + 2.0 * across, c))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, c)| c),
        };
        path(next?).cloned()
    }

    /// A disc too small to carry its whole name, so that something else says it.
    pub(super) fn unnamed(&self, path: &Path) -> Option<(Circle, &Node)> {
        let discs = self.drawn.iter().zip(&self.scene.labels);
        let (circle, label, node) = discs
            .filter_map(|(c, label)| Some((c, label, self.scene.nodes.get(c.index)?)))
            .find(|(_, _, node)| node.path == path)?;
        let whole = label
            .as_ref()
            .is_some_and(|[name, _]| name.text == node.name);
        (!whole).then_some((*circle, node))
    }

    #[cfg(feature = "ui-lab")]
    pub(super) fn disc(&self, name: &str) -> Option<Circle> {
        let on = |c: &&Circle| self.scene.nodes[c.index].name.as_ref() == name;
        self.drawn.iter().find(on).copied()
    }
}

pub(super) struct BubbleMap {
    pub panel: WeakEntity<CleanupPanel>,
    pub root: PathBuf,
    pub nodes: Arc<Vec<Node>>,
    pub icons: Icons,
    pub revision: u64,
    pub selected: Option<PathBuf>,
    pub hovered: Option<PathBuf>,
    pub cache: Rc<RefCell<Cache>>,
    pub ink: Ink,
    /// Opaque colour of the sheet, under a disc that rises.
    pub ground: Hsla,
    pub on_accent: Hsla,
    pub windows: bool,
    pub instant: bool,
}

/// How one disc is painted.
struct Paint<'a> {
    node: &'a Node,
    icon: Option<&'a FileIcon>,
    label: Option<&'a [ShapedLine; 2]>,
    circle: Circle,
    /// Radius at rest: it decides what the disc carries, not the camera.
    rest: f32,
    lift: f32,
    selected: bool,
    alpha: f32,
    labels: f32,
}

impl BubbleMap {
    fn lay_out(&self, size: Size<Pixels>, zoom: f32, font: &Font, window: &Window) -> Scene {
        let circles = packing::pack(
            &self.nodes.iter().map(|n| n.bytes).collect::<Vec<_>>(),
            f32::from(size.width),
            f32::from(size.height),
        );
        let labels = circles
            .iter()
            .map(|c| {
                let node = &self.nodes[c.index];
                let named = c.radius >= NAME_FROM * zoom;
                named.then(|| self.label(node, false, false, c.radius, zoom, font, window))
            })
            .collect();
        Scene {
            root: self.root.clone(),
            nodes: self.nodes.clone(),
            icons: self.icons.clone(),
            circles,
            labels,
        }
    }

    /// Icon side, and how far above the centre the icon, name and size start.
    fn stack(radius: f32, zoom: f32) -> (f32, f32) {
        let icon = (radius * 0.52).clamp(24.0 * zoom, 88.0 * zoom);
        let height = icon + (4.0 + NAME_LINE + SIZE_LINE) * zoom;
        // The icon weighs more than the words under it: the optical middle is a bit lower.
        (icon, height * 0.5 + 1.0 * zoom)
    }

    #[allow(clippy::too_many_arguments)]
    fn label(
        &self,
        node: &Node,
        selected: bool,
        share: bool,
        radius: f32,
        zoom: f32,
        font: &Font,
        window: &Window,
    ) -> [ShapedLine; 2] {
        // Each line may be as long as the disc is wide where the line ends.
        let (icon, above) = Self::stack(radius, zoom);
        let width = |bottom: f32| {
            let below = bottom - above;
            2.0 * (radius * radius - below * below).max(0.0).sqrt() - 14.0 * zoom
        };
        let name_end = icon + (4.0 + NAME_LINE) * zoom;
        let mut medium = font.clone();
        medium.weight = FontWeight::MEDIUM;
        let detail = if share {
            format!("{} · {}", node.size, node.share)
        } else {
            node.size.to_string()
        };
        let name_color = if selected {
            self.on_accent
        } else {
            self.ink.fg
        };
        [
            shape_name(
                &node.name,
                &medium,
                px(13.0 * zoom),
                name_color,
                width(name_end),
                window,
            ),
            shape_text_truncated(
                &detail,
                font,
                px(12.0 * zoom),
                self.ink.muted,
                width(name_end + SIZE_LINE * zoom),
                window,
            ),
        ]
    }

    fn paint_disc(&self, disc: Paint, zoom: f32, font: &Font, window: &mut Window, cx: &mut App) {
        let origin = self.cache.borrow().bounds.origin;
        let Paint { node, circle, .. } = disc;
        let radius = circle.radius * (1.0 + 0.03 * disc.lift);
        let center = point(origin.x + px(circle.x), origin.y + px(circle.y));
        let bounds = Bounds {
            origin: point(center.x - px(radius), center.y - px(radius)),
            size: size(px(radius * 2.0), px(radius * 2.0)),
        };
        let corners = Corners::all(px(radius));
        window.with_element_opacity(Some(disc.alpha.clamp(0.0, 1.0)), |window| {
            if disc.lift > 0.01 {
                let mut shadows = kit::card_shadow(self.ink.dark);
                for shadow in &mut shadows {
                    shadow.color = shadow.color.opacity(disc.lift);
                }
                window.paint_drop_shadows(bounds, corners, &shadows);
                // The fill is translucent: without this the shadow would show through it.
                paint_rounded(window, bounds, radius, self.ground.opacity(disc.lift));
            }
            // Folders wear the accent, everything else stays neutral.
            let (tint, strength) = match (node.directory, self.ink.dark) {
                (true, false) => (self.ink.accent, 0.13),
                (true, true) => (self.ink.accent, 0.25),
                (false, false) => (self.ink.fg, 0.05),
                (false, true) => (self.ink.fg, 0.09),
            };
            let named = disc.label.is_some();
            let strength = strength * (1.0 + 0.25 * disc.lift);
            let (top, bottom) = match (disc.selected, named) {
                (true, true) => (strength * 1.6, strength * 1.9),
                (true, false) => (0.95, 0.95),
                (false, _) => (strength * 0.75, strength * 1.3),
            };
            let tint = if disc.selected { self.ink.accent } else { tint };
            window.paint_quad(quad(
                bounds,
                corners,
                linear_gradient(
                    180.0,
                    linear_color_stop(tint.opacity(top), 0.0),
                    linear_color_stop(tint.opacity(bottom), 1.0),
                ),
                Edges::default(),
                transparent_black(),
                BorderStyle::default(),
            ));
        });
        if disc.rest < ICON_FROM * zoom {
            return;
        }
        let alpha = (disc.alpha * disc.labels).clamp(0.0, 1.0);
        window.with_element_opacity(Some(alpha), |window| {
            let (icon, above) = if disc.label.is_some() {
                Self::stack(disc.rest, zoom)
            } else {
                let icon = (disc.rest * 0.95).clamp(16.0 * zoom, 40.0 * zoom);
                (icon, icon * 0.5)
            };
            let top = circle.y - above;
            self.paint_icon(&disc, origin, top, icon, window, cx);
            let Some(resting) = disc.label else {
                return;
            };
            let pointed;
            let [name, detail] = if disc.selected || disc.lift > 0.5 {
                let share = disc.lift > 0.5;
                pointed = self.label(node, disc.selected, share, disc.rest, zoom, font, window);
                &pointed
            } else {
                resting
            };
            let name_top = origin.y + px(top + icon + 4.0 * zoom);
            if disc.selected {
                // As in Finder, the name wears the selection.
                let pill = Bounds {
                    origin: point(center.x - name.width() * 0.5 - px(7.0 * zoom), name_top),
                    size: size(name.width() + px(14.0 * zoom), px((NAME_LINE + 1.0) * zoom)),
                };
                paint_rounded(window, pill, 5.0 * zoom, self.ink.accent);
            }
            let lines = [(name, 0.0, NAME_LINE), (detail, NAME_LINE + 1.0, SIZE_LINE)];
            for (line, below, height) in lines {
                let at = point(center.x - line.width() * 0.5, name_top + px(below * zoom));
                let _ = line.paint(at, px(height * zoom), TextAlign::Left, None, window, cx);
            }
        });
    }

    fn paint_icon(
        &self,
        disc: &Paint,
        origin: Point<Pixels>,
        top: f32,
        side: f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        let texture = disc.icon.and_then(|icon| icon.texture_for_size(side));
        let Some(texture) = texture else {
            let glyph = if disc.node.path.as_os_str().is_empty() {
                AtlasIcon::DotsThree
            } else if disc.node.directory {
                AtlasIcon::Folder
            } else {
                AtlasIcon::File
            };
            let slot = Slot::new(disc.circle.x - side * 0.5, top, side, side);
            let color = if disc.node.directory {
                self.ink.accent
            } else {
                self.ink.muted
            };
            paint_theme_icon(
                window,
                cx,
                origin,
                slot,
                glyph,
                self.windows,
                side * 0.8,
                color,
            );
            return;
        };
        let natural = texture.size(0);
        let (w, h) = (
            i32::from(natural.width).max(1) as f32,
            i32::from(natural.height).max(1) as f32,
        );
        let fit = side / w.max(h);
        let bounds = Bounds {
            origin: point(
                origin.x + px(disc.circle.x - w * fit * 0.5),
                origin.y + px(top + (side - h * fit) * 0.5),
            ),
            size: size(px(w * fit), px(h * fit)),
        };
        let _ = window.paint_image(bounds, bounds, Corners::default(), texture, 0, false);
    }

    fn paint_scene(
        &self,
        scene: &Scene,
        view: View,
        zoom: f32,
        font: &Font,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (circle, label) in scene.circles.iter().zip(&scene.labels) {
            let disc = Paint {
                node: &scene.nodes[circle.index],
                icon: scene.icons.get(circle.index).and_then(Option::as_ref),
                label: label.as_ref(),
                circle: view.see(*circle),
                rest: circle.radius,
                lift: 0.0,
                selected: false,
                alpha: view.discs,
                labels: view.labels,
            };
            self.paint_disc(disc, zoom, font, window, cx);
        }
    }
}

impl IntoElement for BubbleMap {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for BubbleMap {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> {
        Some("cleanup-bubbles".into())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        let _span = crate::perf::span("cleanup.map.prepaint");
        let key = Key {
            revision: self.revision,
            size: bounds.size,
            zoom: f32::from(window.rem_size()) / crate::ui::BASE_PX,
            font: chrome_ui_font(window),
            ink: [self.ink.fg, self.ink.muted],
        };
        let mut cache = self.cache.borrow_mut();
        let cache = &mut *cache;
        cache.bounds = bounds;
        if cache.key.as_ref() != Some(&key) {
            cache.rebuilds += 1;
            crate::perf::count("cleanup.map.rebuild");
            let scene = self.lay_out(bounds.size, key.zoom, &key.font, window);
            let left = std::mem::replace(&mut cache.scene, scene);
            let resized = cache.key.as_ref().is_some_and(|old| old.size != key.size);
            if left.root != cache.scene.root || resized {
                cache.discs.clear();
                let under_way = cache.travel.take();
                if !resized && !self.instant {
                    cache.travel = Travel::between(left, &cache.scene);
                }
                // Back before the end of the way: from where the camera is.
                if let (Some(travel), Some(old)) = (&mut cache.travel, under_way) {
                    if old.left.root == cache.scene.root {
                        travel.depth = old.depth;
                    }
                }
            }
            cache.arrive = !resized && cache.travel.is_none();
            cache.key = Some(key);
        }
        // Some icons come later than the discs that carry them.
        cache.scene.icons = self.icons.clone();
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _span = crate::perf::span("cleanup.map.paint");
        let now = Instant::now();
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let font = chrome_ui_font(window);
        let instant = self.instant;
        let mut moving = false;
        // Where everything is now, then the painting, which only reads.
        let (scene, view, left, discs, melt) = {
            let mut cache = self.cache.borrow_mut();
            let cache = &mut *cache;
            let mut view = View::REST;
            let mut left = None;
            let mut melt = 0.0;
            if let Some(travel) = &mut cache.travel {
                let target = if travel.inwards { 1.0 } else { 0.0 };
                let spring = kit::PANEL.config();
                let (depth, travelling) = travel
                    .depth
                    .sample_with_precision(target, instant, now, spring, 0.002);
                if travelling {
                    moving = true;
                    let depth = depth.clamp(0.0, 1.0);
                    // Discs cross the edges of the map only on the way, never at either end.
                    melt = 4.0 * depth * (1.0 - depth);
                    let (outer, inner) = travel.views(depth, bounds.size);
                    let (now, then) = if travel.inwards {
                        (inner, outer)
                    } else {
                        (outer, inner)
                    };
                    view = now;
                    left = Some((travel.left.clone(), then));
                } else {
                    cache.travel = None;
                }
            }
            let arrive = cache.arrive && !instant;
            let mut discs = Vec::with_capacity(cache.scene.circles.len());
            for circle in &cache.scene.circles {
                let path = &cache.scene.nodes[circle.index].path;
                if !cache.discs.contains_key(path) {
                    let at = |value| RetainedSpring::new(value, now);
                    let disc = Disc {
                        x: at(circle.x),
                        y: at(circle.y),
                        radius: at(circle.radius * if arrive { 0.8 } else { 1.0 }),
                        lift: at(0.0),
                        shown: at(if arrive { 0.0 } else { 1.0 }),
                    };
                    cache.discs.insert(path.clone(), disc);
                }
                let Some(disc) = cache.discs.get_mut(path) else {
                    continue;
                };
                let over = self.hovered.as_ref() == Some(path);
                let glide = kit::GLIDE.config();
                let settle = kit::PANEL.config();
                let mut follow = |spring: &mut RetainedSpring, target, config, epsilon| {
                    let (value, still) =
                        spring.sample_with_precision(target, instant, now, config, epsilon);
                    moving |= still;
                    value
                };
                let place = Circle {
                    x: follow(&mut disc.x, circle.x, settle, 0.1),
                    y: follow(&mut disc.y, circle.y, settle, 0.1),
                    radius: follow(&mut disc.radius, circle.radius, settle, 0.1).max(0.0),
                    index: circle.index,
                };
                let lift = follow(&mut disc.lift, f32::from(u8::from(over)), glide, 0.004);
                let shown = follow(&mut disc.shown, 1.0, settle, 0.004);
                discs.push((view.see(place), circle.radius, lift, shown));
            }
            cache.drawn = discs.iter().map(|disc| disc.0).collect();
            (cache.scene.clone(), view, left, discs, melt)
        };
        if moving {
            window.request_animation_frame();
        }
        let mask = ContentMask {
            bounds,
            fade_out: Edges::all(px(28.0 * zoom * melt)),
        };
        window.with_content_mask(Some(mask), |window| {
            if let Some((left, view)) = left {
                self.paint_scene(&left, view, zoom, &font, window, cx);
            }
            // The disc under the pointer rises above its neighbours: it comes last.
            for raised in [false, true] {
                for (position, (circle, rest, lift, shown)) in discs.iter().enumerate() {
                    if (*lift > 0.01) != raised {
                        continue;
                    }
                    let node = &scene.nodes[circle.index];
                    let disc = Paint {
                        node,
                        icon: scene.icons.get(circle.index).and_then(Option::as_ref),
                        label: scene.labels.get(position).and_then(Option::as_ref),
                        circle: *circle,
                        rest: *rest,
                        lift: *lift,
                        selected: self.selected.as_ref() == Some(&node.path),
                        alpha: view.discs * shown,
                        labels: view.labels,
                    };
                    self.paint_disc(disc, zoom, &font, window, cx);
                }
            }
        });
        let (panel, cache, over) = (self.panel.clone(), self.cache.clone(), hitbox.clone());
        window.on_mouse_event::<MouseDownEvent>(move |event, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !over.is_hovered(window)
            {
                return;
            }
            let path = cache.borrow().hit(event.position);
            let _ = panel.update(cx, |panel, cx| {
                panel.map_click(path, event.click_count, cx);
            });
        });
        let (panel, cache, over) = (self.panel.clone(), self.cache.clone(), hitbox.clone());
        window.on_mouse_event::<MouseMoveEvent>(move |event, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let inside = over.is_hovered(window);
            // Outside, the rows of the list say what is pointed out.
            let was_inside = std::mem::replace(&mut cache.borrow_mut().inside, inside);
            if !inside && !was_inside {
                return;
            }
            let path = cache.borrow().hit(event.position).filter(|_| inside);
            let _ = panel.update(cx, |panel, cx| panel.hover(path, cx));
        });
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI has a `test` attribute of its own.
    use super::{packing, Node, Scene, Travel};
    use gpui::{px, size, SharedString};
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
    };

    fn scene(root: &str, children: &[&str]) -> Scene {
        let nodes = children.iter().map(|name| Node {
            path: if name.is_empty() {
                PathBuf::new()
            } else {
                Path::new(root).join(name)
            },
            name: SharedString::default(),
            size: SharedString::default(),
            share: SharedString::default(),
            bytes: 1,
            directory: true,
        });
        Scene {
            root: root.into(),
            nodes: Arc::new(nodes.collect()),
            circles: packing::pack(&vec![1; children.len()], 400.0, 300.0),
            ..Scene::default()
        }
    }

    #[test]
    fn the_camera_leaves_from_the_disc_and_ends_on_the_whole_map() {
        let room = size(px(400.0), px(300.0));
        let (disk, photos) = (
            scene("/", &["Music", "Photos", ""]),
            scene("/Photos", &["2026"]),
        );
        let down = Travel::between(disk.clone(), &photos).expect("a disc to enter");
        assert!(down.inwards);
        assert_eq!(disk.nodes[down.disc.index].path, Path::new("/Photos"));
        let (outer, _) = down.views(0.0, room);
        let seen = outer.see(down.disc);
        assert!(
            (seen.x - down.disc.x).abs() < 0.01 && (seen.radius - down.disc.radius).abs() < 0.01
        );
        let (outer, inner) = down.views(1.0, room);
        let seen = outer.see(down.disc);
        assert!(
            (seen.x - 200.0).abs() < 0.01 && seen.radius >= 249.0,
            "it covers the map"
        );
        assert!((inner.scale - 1.0).abs() < 0.001 && inner.discs > 0.99 && outer.discs < 0.01);

        let up = Travel::between(photos, &disk).expect("a disc to come back to");
        assert!(!up.inwards && up.disc.index == down.disc.index);
        // Small folders share one disc; unrelated folders have none.
        let small = scene("/Documents/2026", &["a"]);
        let into = Travel::between(disk.clone(), &small).expect("the disc of the small entries");
        assert!(disk.nodes[into.disc.index].path.as_os_str().is_empty());
        assert!(Travel::between(scene("/a", &["b"]), &scene("/c", &["d"])).is_none());
    }
}
