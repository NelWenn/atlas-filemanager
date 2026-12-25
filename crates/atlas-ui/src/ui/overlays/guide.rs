//! Feature guide: short pages, one per subject, and a coach that points at the real
//! controls while the user tries the steps of a page.
//!
//! The coach moves on by itself. A step is recognised from the `Action`s that flow
//! through `process_actions`, or from a change in the state it watches, so shortcuts,
//! menus and clicks all count. Subjects tried to the end are remembered in settings.

use super::mini_window::{mini_card, mini_window, Look};
use crate::app::theme::{has_two_looks, paired_theme};
use crate::app::App;
use crate::input::action::Action;
use crate::ui::icons::{file_type_icon, icon, AtlasIcon};
use crate::ui::kit::hue;
use crate::ui::overlay_focus::OverlayClaim;
use crate::ui::{kit, personalize, rem_px, BASE_PX};
use atlas_model::file_entry::FileKind;
use atlas_model::overlay::GuideCoach;
use atlas_model::profiles::DEFAULT_THEME;
use atlas_model::settings::ViewMode;
use gpui::prelude::*;
use gpui::{
    deferred, div, point, px, AnyElement, AvailableSpace, Bounds, ColorExt as _, Context, Div,
    Entity, Hsla, KeyDownEvent, MouseButton, Pixels, Point, ScrollHandle, SharedString, Size,
    Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::kbd::Kbd;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};

const WIDTH: f32 = 820.0;

struct Step {
    /// Command id whose (remappable) shortcut is shown next to the step.
    command: Option<&'static str>,
    /// Detects the step being done, by shortcut or by any manual route.
    hit: Option<fn(&Action) -> bool>,
    /// Fingerprint of app state; any change means the user did the step, even
    /// through a path that never goes through `process_actions`.
    probe: Option<fn(&App) -> u64>,
    /// i18n key of the control the sentence quotes, so both always read the same.
    label: Option<&'static str>,
    /// Offer the optional icon-theme downloads under this step.
    icons: bool,
    /// What the coach points at: a [`guide_anchor`] or the id of a toolbar button.
    anchor: Option<&'static str>,
}

struct Topic {
    /// i18n key prefix: `guide_<id>_name|about|step1..`.
    id: &'static str,
    glyph: AtlasIcon,
    hue: u32,
    steps: &'static [Step],
}

impl Topic {
    /// Steps the coach walks through: whatever follows the last one it can recognise
    /// happens in another window and is only read in the guide.
    fn coached(&self) -> usize {
        self.steps
            .iter()
            .rposition(|step| step.hit.is_some() || step.probe.is_some())
            .map_or(0, |last| last + 1)
    }
}

const fn read(command: Option<&'static str>) -> Step {
    Step {
        command,
        hit: None,
        probe: None,
        label: None,
        icons: false,
        anchor: None,
    }
}

const fn step(command: Option<&'static str>, hit: fn(&Action) -> bool) -> Step {
    let mut step = read(command);
    step.hit = Some(hit);
    step
}

impl Step {
    const fn watch(mut self, probe: fn(&App) -> u64) -> Self {
        self.probe = Some(probe);
        self
    }

    const fn quote(mut self, label: &'static str) -> Self {
        self.label = Some(label);
        self
    }

    const fn icons(mut self) -> Self {
        self.icons = true;
        self
    }

    const fn at(mut self, anchor: &'static str) -> Self {
        self.anchor = Some(anchor);
        self
    }
}

fn fp<T: std::hash::Hash>(v: &T) -> u64 {
    use std::hash::Hasher as _;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn watch_view(app: &App) -> u64 {
    fp(&format!(
        "{:?}",
        app.state.active_tab_data().map(|t| t.view_mode.clone())
    ))
}
fn watch_group(app: &App) -> u64 {
    fp(&format!(
        "{:?}",
        app.state.active_tab_data().map(|t| t.group_by)
    ))
}
fn watch_inspector(app: &App) -> u64 {
    fp(&app.state.settings.show_inspector)
}
fn watch_panes(app: &App) -> u64 {
    fp(&app.state.all_pane_tile_ids().len())
}
fn watch_goto(app: &App) -> u64 {
    fp(&app.state.overlay.show_goto_bar)
}
fn watch_palette(app: &App) -> u64 {
    fp(&app.state.overlay.show_palette)
}
fn watch_settings(app: &App) -> u64 {
    fp(&app.state.overlay.show_settings)
}
fn watch_theme(app: &App) -> u64 {
    fp(&app.state.profiles.active().theme)
}
fn watch_converter(app: &App) -> u64 {
    fp(&app.converter.is_some())
}
fn watch_extensions(app: &App) -> u64 {
    fp(&app.state.ext.show_manager)
}
fn watch_quick_look(app: &App) -> u64 {
    fp(&app.quick_look_open)
}
fn watch_cleanup(app: &App) -> u64 {
    fp(&app.cleanup_panel.is_some())
}
#[cfg(feature = "provider-host")]
fn watch_cloud(app: &App) -> u64 {
    fp(&app.state.cloud.show_add_dialog)
}
#[cfg(not(feature = "provider-host"))]
fn watch_cloud(_: &App) -> u64 {
    0
}

fn is_noise(a: &Action) -> bool {
    matches!(
        a,
        Action::OpenPalette
            | Action::ClosePalette
            | Action::CloseOverlays
            | Action::OpenGuide(_)
            | Action::CloseGuide
            | Action::SetGuideTopic(_)
            | Action::StartGuideCoach(_)
            | Action::StopGuideCoach
            | Action::DownloadIconTheme(_)
    )
}

static TOPICS: [Topic; 11] = [
    Topic {
        id: "goto",
        glyph: AtlasIcon::Search,
        hue: hue::BLUE,
        steps: &[
            step(Some("nav.goto"), |a| matches!(a, Action::OpenGotoBar))
                .watch(watch_goto)
                .at("sidebar-open-goto"),
            step(None, |a| {
                matches!(a, Action::Navigate { .. } | Action::NavigateLocation { .. })
            }),
        ],
    },
    Topic {
        id: "commands",
        glyph: AtlasIcon::Command,
        hue: hue::GRAY,
        steps: &[
            step(Some("sys.palette"), |a| matches!(a, Action::OpenPalette)).watch(watch_palette),
            step(None, |a| !is_noise(a)),
        ],
    },
    Topic {
        id: "views",
        glyph: AtlasIcon::Grid,
        hue: hue::INDIGO,
        steps: &[
            step(None, |a| matches!(a, Action::SetViewMode(_)))
                .watch(watch_view)
                .at(ANCHOR_VIEWS),
            step(None, |a| matches!(a, Action::SetGroupBy(_)))
                .watch(watch_group)
                .at(ANCHOR_VIEWS),
            read(Some("view.quick-look")).watch(watch_quick_look),
            step(Some("view.inspector"), |a| {
                matches!(a, Action::ToggleInspector)
            })
            .watch(watch_inspector)
            .at("header-inspector"),
        ],
    },
    Topic {
        id: "panes",
        glyph: AtlasIcon::SplitHorizontal,
        hue: hue::TEAL,
        steps: &[
            step(Some("pane.split-h"), |a| {
                matches!(
                    a,
                    Action::SplitHorizontalFocused | Action::SplitVerticalFocused
                )
            })
            .watch(watch_panes)
            .quote("cmd_pane_split_h_title")
            .at(ANCHOR_VIEWS),
            step(Some("tab.new"), |a| {
                matches!(a, Action::NewTabFocused | Action::NewTab(_))
            })
            .watch(watch_panes),
            step(Some("pane.close"), |a| {
                matches!(a, Action::CloseFocusedPane)
            })
            .watch(watch_panes),
        ],
    },
    Topic {
        id: "convert",
        glyph: AtlasIcon::ArrowsLeftRight,
        hue: hue::GREEN,
        steps: &[
            read(None),
            step(Some("files.convert"), |a| {
                matches!(a, Action::OpenConverter)
            })
            .watch(watch_converter),
        ],
    },
    Topic {
        id: "analyze",
        glyph: AtlasIcon::HardDrive,
        hue: hue::GRAY,
        steps: &[
            read(None).at("drives:body"),
            read(None)
                .watch(watch_cleanup)
                .quote("sidebar_analyze_space")
                .at("drives:body"),
        ],
    },
    Topic {
        id: "vault",
        glyph: AtlasIcon::Lock,
        hue: hue::ORANGE,
        steps: &[
            read(None).quote("vault_context_protect"),
            read(None).quote("vault_context_unlock"),
        ],
    },
    Topic {
        id: "tags",
        glyph: AtlasIcon::Tag,
        hue: hue::RED,
        steps: &[
            step(None, |a| {
                matches!(
                    a,
                    Action::OpenCreateTagOverlay { .. } | Action::CreateTag { .. }
                )
            })
            .quote("sidebar_tags")
            .at(ANCHOR_TAGS),
            step(None, |a| matches!(a, Action::AssignTagToFiles { .. })).at("tags:body"),
            step(None, |a| matches!(a, Action::OpenTagResults { .. })).at("tags:body"),
        ],
    },
    Topic {
        id: "cloud",
        glyph: AtlasIcon::Cloud,
        hue: hue::BLUE,
        steps: &[
            read(None)
                .watch(watch_cloud)
                .quote("cloud_add_row")
                .at("cloud:body"),
            read(None),
        ],
    },
    Topic {
        id: "themes",
        glyph: AtlasIcon::Palette,
        hue: hue::PURPLE,
        steps: &[
            step(Some("sys.settings"), |a| matches!(a, Action::OpenSettings))
                .watch(watch_settings)
                .at("sidebar-settings"),
            step(None, |a| {
                matches!(a, Action::SetTheme(_) | Action::SetAppearance(_))
            })
            .watch(watch_theme)
            .quote("sp_cat_appearance"),
            step(None, |a| matches!(a, Action::DownloadIconTheme(_))).icons(),
        ],
    },
    Topic {
        id: "extensions",
        glyph: AtlasIcon::PuzzlePiece,
        hue: hue::PINK,
        steps: &[
            step(Some("ext.manager"), |a| matches!(a, Action::OpenExtManager))
                .watch(watch_extensions),
            read(None),
            read(None),
        ],
    },
];

/// View switcher and options menu of the focused pane.
pub(crate) const ANCHOR_VIEWS: &str = "views";
/// Sidebar sections: their header and, as `<id>:body`, their rows.
pub(crate) const ANCHOR_DRIVES: &str = "drives";
pub(crate) const ANCHOR_TAGS: &str = "tags";
pub(crate) const ANCHOR_CLOUD: &str = "cloud";

/// Optional icon-theme downloads: (`icon-manager` command id, label).
const ICON_THEMES: [(&str, &str); 3] = [
    ("icon-manager.download-material", "Material"),
    ("icon-manager.download-catppuccin", "Catppuccin"),
    ("icon-manager.download-flow", "Flow"),
];

/// `on_prepaint_child` recorder publishing `id`'s window bounds for the coach.
/// Writes only when the bounds moved, so steady frames stay free.
pub(crate) fn guide_anchor(
    id: &'static str,
    view: &Entity<App>,
) -> impl Fn(Bounds<Pixels>, &mut Window, &mut gpui::App) + 'static {
    let view = view.clone();
    move |bounds, _, cx| {
        if view.read(cx).guide_anchors.get(id) != Some(&bounds) {
            view.update(cx, |this, _| {
                this.guide_anchors.insert(id, bounds);
            });
        }
    }
}

fn tr(id: &str, part: &str) -> String {
    let key = format!("guide_{id}_{part}");
    rust_i18n::t!(key.as_str()).to_string()
}

/// Sentence of the `n`th step of a topic.
fn step_text(topic: &Topic, n: usize, step: &Step) -> String {
    let key = format!("guide_{}_step{}", topic.id, n + 1);
    let label = step.label.map(|key| rust_i18n::t!(key)).unwrap_or_default();
    rust_i18n::t!(key.as_str(), name = label).to_string()
}

fn demo(name: &str) -> String {
    tr("demo", name)
}

fn icon_theme_buttons(cx: &mut Context<App>) -> Div {
    h_flex()
        .flex_wrap()
        .gap(rem_px(6.0))
        .children(ICON_THEMES.map(|(command, name)| {
            Button::new(SharedString::from(command))
                .small()
                .label(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.process_actions([Action::DownloadIconTheme(command.to_string())]);
                    cx.notify();
                }))
        }))
}

/// Part of Atlas shown out of its window, on the soft tile that heads a page.
fn sample(width: f32, cx: &gpui::App) -> Div {
    let ink = kit::ink(cx);
    v_flex()
        .w(rem_px(width))
        .max_w_full()
        .p(rem_px(6.0))
        .rounded(rem_px(kit::MENU_RADIUS))
        .rounded_smoothing_ios()
        .bg(kit::raised_card(cx))
        .border_1()
        .border_color(ink.hairline)
        .shadow(kit::card_shadow(ink.dark))
}

fn sample_row(
    id: usize,
    current: bool,
    glyph: AnyElement,
    name: impl Into<SharedString>,
    cx: &gpui::App,
) -> gpui::Stateful<Div> {
    kit::menu_row(id, current, true, cx)
        .child(glyph)
        .child(div().flex_1().min_w(px(0.0)).truncate().child(name.into()))
}

/// Side of its target the coach's card sits on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Right,
    Below,
    Above,
    Left,
}

/// Where the coach's card goes: beside a list, under a toolbar button, on the first side
/// with room for it, and always inside the window.
fn coach_place(
    room: Size<Pixels>,
    target: Bounds<Pixels>,
    card: Size<Pixels>,
    gap: Pixels,
) -> (Side, Point<Pixels>) {
    let margin = px(12.0);
    let place = |side: Side| match side {
        Side::Right => point(target.right() + gap, target.center().y - card.height / 2.0),
        Side::Left => point(
            target.left() - gap - card.width,
            target.center().y - card.height / 2.0,
        ),
        Side::Below => point(target.center().x - card.width / 2.0, target.bottom() + gap),
        Side::Above => point(
            target.center().x - card.width / 2.0,
            target.top() - gap - card.height,
        ),
    };
    let fits = |side: Side| {
        let at = place(side);
        match side {
            Side::Right => at.x + card.width + margin <= room.width,
            Side::Left => at.x >= margin,
            Side::Below => at.y + card.height + margin <= room.height,
            Side::Above => at.y >= margin,
        }
    };
    let sides = if target.size.width > px(60.0) {
        [Side::Right, Side::Below, Side::Above, Side::Left]
    } else {
        [Side::Below, Side::Above, Side::Right, Side::Left]
    };
    let side = sides.into_iter().find(|s| fits(*s)).unwrap_or(sides[0]);
    let at = place(side);
    let inside = |at: Pixels, card: Pixels, room: Pixels| at.min(room - card - margin).max(margin);
    let origin = point(
        inside(at.x, card.width, room.width),
        inside(at.y, card.height, room.height),
    );
    (side, origin)
}

/// The card's pointer, over its edge so that both read as one outline.
fn paint_arrow(
    side: Side,
    card: Bounds<Pixels>,
    target: Point<Pixels>,
    zoom: f32,
    fill: Hsla,
    edge: Hsla,
    window: &mut Window,
) {
    let half = px(9.0 * zoom);
    let height = px(8.0 * zoom);
    // Clear of the card's rounded corners.
    let clear = px(kit::MENU_RADIUS * zoom) + half;
    let x = target.x.min(card.right() - clear).max(card.left() + clear);
    let y = target.y.min(card.bottom() - clear).max(card.top() + clear);
    let border = px(1.0);
    let (a, b, tip) = match side {
        Side::Right => {
            let base = card.left() + border;
            (
                point(base, y - half),
                point(base, y + half),
                point(base - height, y),
            )
        }
        Side::Left => {
            let base = card.right() - border;
            (
                point(base, y - half),
                point(base, y + half),
                point(base + height, y),
            )
        }
        Side::Below => {
            let base = card.top() + border;
            (
                point(x - half, base),
                point(x + half, base),
                point(x, base - height),
            )
        }
        Side::Above => {
            let base = card.bottom() - border;
            (
                point(x - half, base),
                point(x + half, base),
                point(x, base + height),
            )
        }
    };
    let near = |from: Point<Pixels>| tip + (from - tip) * 0.24;
    for (mut path, color) in [
        (gpui::PathBuilder::fill(), fill),
        (gpui::PathBuilder::stroke(border), edge),
    ] {
        path.move_to(a);
        path.line_to(near(a));
        path.curve_to(near(b), tip);
        path.line_to(b);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

impl App {
    fn guide_done(&self, topic: &Topic) -> bool {
        self.state
            .settings
            .guide_done
            .iter()
            .any(|id| id == topic.id)
    }

    /// Move the coach to `step` of `topic`. Past the last one it leaves, and the topic
    /// counts as practised.
    pub(crate) fn guide_set_step(&mut self, topic: usize, step: usize) {
        self.state.overlay.guide_coach = None;
        let Some(t) = TOPICS.get(topic) else {
            return;
        };
        if step < t.coached() {
            self.state.overlay.guide_coach = Some(GuideCoach {
                topic,
                step,
                base: u64::MAX,
            });
        } else if !self.guide_done(t) {
            self.state.settings.guide_done.push(t.id.to_string());
            atlas_core::util::config::save_settings(&self.state.settings);
        }
    }

    /// Advance the coach when `action` completes its current step.
    pub(crate) fn observe_guide(&mut self, action: &Action) {
        let Some(GuideCoach { topic, step, .. }) = self.state.overlay.guide_coach else {
            return;
        };
        let hit = TOPICS
            .get(topic)
            .and_then(|t| t.steps.get(step))
            .and_then(|s| s.hit);
        if hit.is_some_and(|hit| hit(action)) {
            self.guide_set_step(topic, step + 1);
        }
    }

    /// First frame of a step: note the state it watches and bring its target into view.
    /// On later ones, move on as soon as that state has changed.
    fn sync_guide_probe(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(coach) = self.state.overlay.guide_coach else {
            return;
        };
        let Some(step) = TOPICS
            .get(coach.topic)
            .and_then(|t| t.steps.get(coach.step))
        else {
            return;
        };
        let now = step.probe.map_or(0, |probe| probe(self));
        if coach.base == u64::MAX {
            self.state.overlay.guide_coach = Some(GuideCoach { base: now, ..coach });
            if let Some(id) = step.anchor {
                self.reveal_guide_target(id, cx);
            }
        } else if now != coach.base {
            // Finishing a topic writes the settings: not while drawing.
            cx.defer_in(window, move |this, _, cx| {
                this.guide_set_step(coach.topic, coach.step + 1);
                cx.notify();
            });
        }
    }

    /// Scroll the sidebar if the section a step points at is out of sight.
    fn reveal_guide_target(&self, id: &str, cx: &mut Context<Self>) {
        let (Some(target), Some((room, scroll)), Some(panel)) = (
            self.guide_anchors.get(id),
            &self.sidebar_scroll_region,
            &self.sidebar_panel,
        ) else {
            return;
        };
        let above = room.top() - target.top();
        // The list fades out over its last row, and a long section keeps its first ones.
        let below = (target.bottom() + px(32.0) - room.bottom()).min(target.top() - room.top());
        let shift = if above > px(0.0) {
            above
        } else if below > px(0.0) {
            -below
        } else {
            return;
        };
        scroll.set_offset(scroll.offset() + point(px(0.0), shift));
        panel.update(cx, |_, cx| cx.notify());
    }

    /// Whether a dialog covers what a step points at. Menus and fields leave it in view.
    fn guide_target_covered(&self) -> bool {
        !matches!(
            self.active_claim(),
            None | Some(
                OverlayClaim::CtxMenu
                    | OverlayClaim::BreadcrumbMenu
                    | OverlayClaim::TypeFilter
                    | OverlayClaim::TagPicker
                    | OverlayClaim::InlineRename
                    | OverlayClaim::SearchFilter
            )
        )
    }

    /// Where the target of a step is, if it is on screen.
    fn guide_target(&self, id: &'static str, zoom: f32) -> Option<Bounds<Pixels>> {
        if let Some(button) = kit::tool_bounds(id) {
            // The sidebar takes its own buttons away with it.
            let shown = self.sidebar_scroll_region.is_some() || !id.starts_with("sidebar");
            return shown.then_some(button);
        }
        let recorded = |id: &str| {
            let bounds = self.guide_anchors.get(id).copied()?;
            (bounds.size.height > px(1.0)).then_some(bounds)
        };
        if id == ANCHOR_VIEWS {
            return recorded(id);
        }
        // Without the space that sets a section apart from the one above.
        let header = |id: &str| {
            let bounds = recorded(id)?;
            let top = bounds.bottom() - px(26.0 * zoom);
            Some(Bounds::from_corners(
                point(bounds.left(), top.max(bounds.top())),
                bounds.bottom_right(),
            ))
        };
        let target = match id.strip_suffix(":body") {
            // A folded section only has its header.
            Some(section) => recorded(id).or_else(|| header(section)),
            None => header(id),
        }?;
        let (room, _) = self.sidebar_scroll_region.as_ref()?;
        let target = target.intersect(room);
        (target.size.height > px(20.0)).then_some(target)
    }

    fn guide_kbd(&self, command: Option<&'static str>) -> Option<Kbd> {
        let mut keys = self.command_shortcut_keystroke(command?)?;
        if keys.key == "space" {
            // The shared key cap only knows its English name.
            keys.key = rust_i18n::t!("guide_key_space").to_string();
        }
        Some(Kbd::new(keys))
    }

    /// Leave the guide and practise `topic`.
    fn guide_practise(&mut self, topic: usize) {
        self.process_actions([Action::StartGuideCoach(topic)]);
        if TOPICS.get(topic).is_some_and(|t| t.id == "extensions") {
            // Their window is the whole exercise: nothing to point at on the way.
            self.process_actions([Action::OpenExtManager]);
        }
    }

    pub(crate) fn render_guide(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let instant = self.still();
        let ink = kit::ink(cx);
        let active = self.state.overlay.guide_topic.min(TOPICS.len() - 1);
        let topic = &TOPICS[active];
        let narrow = kit::narrow(window);

        // The keyboard walks the topics: the open one is always in sight.
        let place =
            window.use_keyed_state("guide-topics", cx, |_, _| (ScrollHandle::new(), usize::MAX));
        let scroll = place.update(cx, |(scroll, shown), _| {
            if *shown != active {
                *shown = active;
                scroll.scroll_to_item(active);
            }
            scroll.clone()
        });
        let topics = TOPICS.iter().enumerate().map(|(ix, t)| {
            let current = ix == active;
            let title = tr(t.id, "name");
            let on_accent = cx.theme().accent_foreground;
            let check = if current { on_accent } else { ink.muted };
            kit::menu_row(t.id, current, true, cx)
                .role(gpui::Role::Tab)
                .aria_label(title.clone())
                .aria_selected(current)
                .h(rem_px(32.0))
                .px(rem_px(if narrow { 6.0 } else { 8.0 }))
                .child(
                    kit::glyph_tile(t.glyph, t.hue, 20.0)
                        // A blue tile would vanish on a blue selection.
                        .when(current, |tile| tile.bg(on_accent.opacity(0.22))),
                )
                .map(|row| {
                    if narrow {
                        return row.tooltip(move |window, cx| {
                            Tooltip::new(title.clone()).build(window, cx)
                        });
                    }
                    row.child(div().flex_1().min_w(px(0.0)).truncate().child(title))
                        .children(
                            self.guide_done(t)
                                .then(|| icon(AtlasIcon::Check, 12.0, check)),
                        )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.process_actions([Action::SetGuideTopic(ix)]);
                        cx.notify();
                    }),
                )
        });
        let index_width = if narrow { 52.0 } else { 216.0 };
        let index = v_flex()
            .flex_none()
            .w(rem_px(index_width))
            .h_full()
            .rounded_l(rem_px(kit::CARD_RADIUS - 1.0))
            .bg(ink.fill)
            .when(!narrow, |index| {
                index.child(
                    kit::dialog_title(rust_i18n::t!("guide_title").to_string())
                        .px(rem_px(18.0))
                        .pt(rem_px(20.0))
                        .pb(rem_px(2.0)),
                )
            })
            .child(
                v_flex()
                    .id("guide-topics")
                    .flex_1()
                    .min_h(px(0.0))
                    .p(rem_px(10.0))
                    .gap(rem_px(1.0))
                    .overflow_y_scroll()
                    .overflow_fade(kit::soft_ends(&scroll))
                    .track_scroll(&scroll)
                    .children(topics),
            );
        // Pictures shrink with the sheet: the widest one needs its whole width.
        let room = (window.viewport_size().width - px(32.0)) / window.rem_size() * BASE_PX;
        let fit = ((room - index_width - 72.0) / 516.0).min(1.0);

        let steps: Vec<AnyElement> = topic
            .steps
            .iter()
            .enumerate()
            .map(|(n, step)| {
                let control = h_flex()
                    .flex_none()
                    .children(step.icons.then(|| icon_theme_buttons(cx)))
                    .children(self.guide_kbd(step.command));
                kit::group_row(step_text(topic, n, step), control).into_any_element()
            })
            .collect();
        let extensions = topic.id == "extensions";
        let installed = extensions.then(|| {
            let count = self
                .ext_registry
                .extensions
                .iter()
                .filter(|e| !e.manifest.hidden)
                .count();
            match count {
                1 => rust_i18n::t!("guide_extensions_count_one"),
                _ => rust_i18n::t!("guide_extensions_count_other", count = count),
            }
            .to_string()
        });
        let page = kit::scroll_area(("guide-page", active), window, cx)
            .flex()
            .flex_col()
            .flex_1()
            .p(rem_px(20.0))
            .pb(rem_px(4.0))
            .gap(rem_px(18.0))
            .child(
                h_flex()
                    .flex_none()
                    .justify_center()
                    .h(rem_px(160.0))
                    .rounded(rem_px(kit::MENU_RADIUS))
                    .rounded_smoothing_ios()
                    .bg(ink.fill)
                    .px(rem_px(16.0))
                    .child(self.guide_picture(topic.id, fit, cx)),
            )
            .child(
                v_flex()
                    .flex_none()
                    .px(rem_px(4.0))
                    .gap(rem_px(4.0))
                    .child(
                        div()
                            .text_size(rem_px(20.0))
                            .line_height(rem_px(26.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(topic.id, "name")),
                    )
                    .child(kit::dialog_text(tr(topic.id, "about"), cx)),
            )
            .child(kit::group(steps, cx))
            .children(installed.map(|text| {
                kit::dialog_text(text, cx)
                    .text_size(rem_px(12.0))
                    .px(rem_px(4.0))
                    .mt(rem_px(-8.0))
            }));
        let buttons = h_flex()
            .flex_none()
            .h(rem_px(64.0))
            .px(rem_px(20.0))
            .gap(rem_px(8.0))
            .child(div().flex_1())
            .child(
                Button::new("guide-close")
                    .label(rust_i18n::t!("guide_close").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.process_actions([Action::CloseGuide]);
                        cx.notify();
                    })),
            )
            .children((topic.coached() > 0).then(|| {
                Button::new("guide-start")
                    .primary()
                    .label(if extensions {
                        rust_i18n::t!("guide_extensions_open").to_string()
                    } else {
                        rust_i18n::t!("guide_try").to_string()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.guide_practise(active);
                        cx.notify();
                    }))
            }));

        let focus = self.overlay_focus(cx);
        let panel = kit::dialog("guide-panel", WIDTH, instant, window, cx)
            .role(gpui::Role::Dialog)
            .aria_modal(true)
            .aria_label(rust_i18n::t!("guide_title").to_string())
            .flex_row()
            .h(rem_px(560.0))
            .p_0()
            .gap_0()
            .track_focus(&focus)
            .capture_key_down(cx.listener(Self::guide_key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(index)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .child(page)
                    .child(buttons),
            );
        let view = cx.entity();
        self.overlay_scrim_custom(
            "scrim-guide",
            view,
            |this| this.process_actions([Action::CloseGuide]),
            focus,
            panel.into_any_element(),
            cx,
        )
    }

    fn guide_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = TOPICS.len() - 1;
        let topic = self.state.overlay.guide_topic.min(last);
        match ev.keystroke.key.as_str() {
            "escape" => self.process_actions([Action::CloseGuide]),
            "up" => self.process_actions([Action::SetGuideTopic(topic.saturating_sub(1))]),
            "down" => self.process_actions([Action::SetGuideTopic((topic + 1).min(last))]),
            // Enter belongs to a button reached with Tab.
            "enter" if self.overlay_focus(cx).is_focused(window) && TOPICS[topic].coached() > 0 => {
                self.guide_practise(topic);
            }
            _ => return,
        }
        // The control that had the keyboard may leave with its page.
        window.focus(&self.overlay_focus(cx), cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// What heads a page: real pieces of Atlas, with names nobody has to read.
    fn guide_picture(&self, id: &str, fit: f32, cx: &gpui::App) -> AnyElement {
        let ink = kit::ink(cx);
        let file = |ext: &str, size: f32| file_type_icon(&FileKind::File, Some(ext), size);
        let folder = |size: f32| file_type_icon(&FileKind::Dir, None, size);
        let dot = |color: u32| {
            div()
                .flex_none()
                .size(rem_px(8.0))
                .rounded_full()
                .bg(gpui::rgb(color))
        };
        match id {
            "goto" => sample(320.0, cx)
                .child(
                    h_flex()
                        .h(rem_px(34.0))
                        .px(rem_px(9.0))
                        .gap(rem_px(9.0))
                        .text_size(rem_px(15.0))
                        .child(icon(AtlasIcon::Search, 15.0, ink.muted))
                        .child(demo("query")),
                )
                .child(
                    div()
                        .h(px(1.0))
                        .mx(rem_px(-6.0))
                        .my(rem_px(6.0))
                        .bg(ink.hairline),
                )
                .child(sample_row(0, true, file("pdf", 18.0), demo("file"), cx))
                .child(sample_row(1, false, folder(18.0), demo("folder"), cx))
                .into_any_element(),
            "commands" => {
                let rows = [
                    (AtlasIcon::Plus, "cmd_tab_new_title", "tab.new"),
                    (
                        AtlasIcon::SplitHorizontal,
                        "cmd_pane_split_h_title",
                        "pane.split-h",
                    ),
                    (AtlasIcon::Gear, "cmd_sys_settings_title", "sys.settings"),
                ];
                sample(340.0, cx)
                    .gap(rem_px(1.0))
                    .children(rows.into_iter().enumerate().map(|(ix, row)| {
                        let (glyph, name, command) = row;
                        let color = if ix == 0 {
                            cx.theme().accent_foreground
                        } else {
                            ink.muted
                        };
                        let name = rust_i18n::t!(name).to_string();
                        sample_row(ix, ix == 0, icon(glyph, 15.0, color), name, cx).children(
                            self.guide_kbd(Some(command))
                                .map(|kbd| div().text_color(color).child(kbd.appearance(false))),
                        )
                    }))
                    .into_any_element()
            }
            "views" => {
                let look = Look::current(cx);
                let views = [
                    ViewMode::Grid,
                    ViewMode::Details,
                    ViewMode::Miller,
                    ViewMode::List,
                ];
                h_flex()
                    .gap(rem_px(12.0))
                    .children(views.map(|view| mini_card(look, &view, 120.0 * fit, 104.0 * fit)))
                    .into_any_element()
            }
            "panes" => {
                let look = Look::current(cx);
                let pane = |view| mini_card(look, &view, 164.0 * fit, 116.0 * fit);
                h_flex()
                    .gap(rem_px(6.0))
                    .child(pane(ViewMode::Grid))
                    .child(pane(ViewMode::Details))
                    .into_any_element()
            }
            "convert" => {
                let side = |ext: &'static str| {
                    v_flex()
                        .items_center()
                        .gap(rem_px(8.0))
                        .child(file(ext, 80.0))
                        .child(format!("Photo.{ext}"))
                };
                h_flex()
                    .gap(rem_px(36.0))
                    .child(side("jpg"))
                    .child(icon(AtlasIcon::ArrowRight, 22.0, ink.muted))
                    .child(side("pdf"))
                    .into_any_element()
            }
            "analyze" => {
                let shares = [
                    (0.26, hue::ORANGE, "sidebar_documents"),
                    (0.18, hue::PURPLE, "sidebar_pictures"),
                    (0.15, hue::PINK, "sidebar_music"),
                    (0.12, hue::BLUE, "sidebar_videos"),
                ];
                sample(420.0, cx)
                    .p(rem_px(18.0))
                    .gap(rem_px(14.0))
                    .child(
                        h_flex()
                            .h(rem_px(16.0))
                            .rounded(rem_px(5.0))
                            .bg(ink.pressed)
                            .children(shares.iter().enumerate().map(|(ix, (share, color, _))| {
                                div()
                                    .h_full()
                                    .w(gpui::relative(*share))
                                    .border_r_1()
                                    .border_color(kit::raised_card(cx))
                                    .when(ix == 0, |part| part.rounded_l(rem_px(5.0)))
                                    .bg(gpui::rgb(*color))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(rem_px(18.0))
                            .children(shares.map(|(_, color, name)| {
                                h_flex()
                                    .gap(rem_px(6.0))
                                    .text_size(rem_px(12.0))
                                    .text_color(ink.muted)
                                    .child(dot(color))
                                    .child(rust_i18n::t!(name).to_string())
                            })),
                    )
                    .into_any_element()
            }
            "vault" => div()
                .relative()
                .child(folder(112.0))
                .child(
                    kit::glyph_tile(AtlasIcon::Lock, hue::ORANGE, 40.0)
                        .absolute()
                        .right(rem_px(-4.0))
                        .bottom(rem_px(8.0))
                        .shadow(kit::card_shadow(ink.dark)),
                )
                .into_any_element(),
            "tags" => {
                let tagged = |ix: usize, glyph: AnyElement, name: String, tags: &[u32]| {
                    sample_row(ix, false, glyph, name, cx).child(
                        h_flex()
                            .gap(rem_px(4.0))
                            .children(tags.iter().map(|tag| dot(*tag))),
                    )
                };
                sample(320.0, cx)
                    .child(tagged(0, folder(18.0), demo("folder"), &[hue::BLUE]))
                    .child(tagged(
                        1,
                        file("pdf", 18.0),
                        demo("file"),
                        &[hue::RED, hue::BLUE],
                    ))
                    .child(tagged(
                        2,
                        file("jpg", 18.0),
                        "Photo.jpg".into(),
                        &[hue::GREEN],
                    ))
                    .into_any_element()
            }
            "cloud" => sample(280.0, cx)
                .children(
                    ["Google Drive", "OneDrive", "Dropbox"]
                        .into_iter()
                        .enumerate()
                        .map(|(ix, name)| {
                            let glyph = icon(AtlasIcon::Cloud, 16.0, ink.accent);
                            sample_row(ix, false, glyph, name, cx).child(dot(hue::GREEN))
                        }),
                )
                .into_any_element(),
            "themes" => {
                let theme = self.state.profiles.active().theme.as_str();
                let name = if has_two_looks(theme) {
                    theme
                } else {
                    DEFAULT_THEME
                };
                let accent = personalize::accent(&self.state.settings);
                h_flex()
                    .gap(rem_px(20.0))
                    .children([false, true].map(|dark| {
                        let look = Look::of(paired_theme(name, dark), accent, cx);
                        mini_window(look, &ViewMode::Grid, 188.0 * fit)
                            .shadow(kit::card_shadow(ink.dark))
                    }))
                    .into_any_element()
            }
            _ => h_flex()
                .gap(rem_px(16.0))
                .children(
                    [
                        (AtlasIcon::FileZip, hue::GREEN),
                        (AtlasIcon::Palette, hue::PURPLE),
                        (AtlasIcon::PuzzlePiece, hue::PINK),
                        (AtlasIcon::Cloud, hue::BLUE),
                        (AtlasIcon::TerminalWindow, hue::GRAY),
                    ]
                    .map(|(glyph, hue)| kit::glyph_tile(glyph, hue, 60.0)),
                )
                .into_any_element(),
        }
    }

    /// The coach: a small card pointing at the real control. The window stays usable;
    /// only the card itself takes clicks.
    pub(crate) fn render_guide_coach(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_guide_probe(window, cx);
        let covered = self.guide_target_covered();
        let found = self.state.overlay.guide_coach.and_then(|coach| {
            let topic = TOPICS.get(coach.topic)?;
            let step = topic.steps.get(coach.step)?;
            // Pointing at something behind a dialog: the step waits for it to close.
            (step.anchor.is_none() || !covered).then_some((coach, topic, step))
        });
        let Some((
            GuideCoach {
                topic: ix, step, ..
            },
            topic,
            current,
        )) = found
        else {
            return div().into_any_element();
        };
        let instant = self.still();
        let shown = kit::appear("guide-coach-in", kit::GLIDE, instant, window, cx);
        let total = topic.coached();
        let theme = cx.theme();
        let (accent, edge) = (theme.accent, theme.border);
        let dim = theme.overlay.opacity(0.55);
        let mut fill = theme.popover;
        fill.alpha = 1.0;

        let card = kit::floating(div().id("guide-coach-card"), kit::MENU_RADIUS, cx)
            .role(gpui::Role::Group)
            .flex()
            .flex_col()
            .w(rem_px(296.0))
            .p(rem_px(14.0))
            .gap(rem_px(12.0))
            .text_size(rem_px(13.0))
            .line_height(rem_px(18.0))
            .occlude()
            .child(
                h_flex()
                    .items_start()
                    .gap(rem_px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(step_text(topic, step, current)),
                    )
                    .children(self.guide_kbd(current.command)),
            )
            .children(current.icons.then(|| icon_theme_buttons(cx)))
            .child(
                h_flex()
                    .gap(rem_px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(rem_px(12.0))
                            .text_color(cx.theme().muted_foreground)
                            .when(total > 1, |place| {
                                place.child(
                                    rust_i18n::t!("guide_step_of", step = step + 1, total = total)
                                        .to_string(),
                                )
                            }),
                    )
                    .children((step + 1 < total).then(|| {
                        Button::new("guide-coach-stop")
                            .ghost()
                            .small()
                            .label(rust_i18n::t!("guide_skip").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.process_actions([Action::StopGuideCoach]);
                                cx.notify();
                            }))
                    }))
                    .child(
                        Button::new("guide-coach-next")
                            .primary()
                            .small()
                            .label(if step + 1 == total {
                                rust_i18n::t!("guide_finish").to_string()
                            } else {
                                rust_i18n::t!("guide_next").to_string()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.guide_set_step(ix, step + 1);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element();

        let app = cx.entity();
        let anchor = current.anchor;
        let overlay = gpui::canvas(
            // After the window itself: its controls have their place for this very frame.
            move |bounds, window, cx| {
                let mut card = card;
                let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
                let room = bounds.size;
                let size = card.layout_as_root(
                    gpui::size(
                        AvailableSpace::Definite(room.width),
                        AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                );
                let target = anchor
                    .and_then(|id| app.read(cx).guide_target(id, zoom))
                    .map(|target| target.dilate(px(2.0 * zoom)));
                let (side, origin) = match target {
                    Some(target) => {
                        let (side, at) = coach_place(room, target, size, px(11.0 * zoom));
                        (Some(side), at)
                    }
                    None => (
                        None,
                        point(
                            (room.width - size.width) / 2.0,
                            room.height - size.height - px(16.0 * zoom),
                        ),
                    ),
                };
                // The springs are made for 0 to 1: hundreds of pixels keep their precision.
                let mut slide = |key: &'static str, to: Pixels| {
                    let to = f32::from(to) / 100.0;
                    px(100.0 * kit::glide(key, to, kit::GLIDE, instant, window, cx))
                };
                let ring = target.map(|target| {
                    let (from, to) = (target.origin, target.bottom_right());
                    Bounds::from_corners(
                        point(slide("coach-left", from.x), slide("coach-top", from.y)),
                        point(slide("coach-right", to.x), slide("coach-bottom", to.y)),
                    )
                });
                let origin = point(slide("coach-x", origin.x), slide("coach-y", origin.y));
                card.prepaint_at(origin, window, cx);
                (card, Bounds::new(origin, size), side.zip(ring), zoom)
            },
            move |bounds, (mut card, place, pointed, zoom), window, cx| {
                if let Some((_, ring)) = pointed {
                    let radius = px(10.0 * zoom);
                    // One border as wide as the window dims all of it but the target.
                    let far = bounds.size.width + bounds.size.height;
                    let mut outline = |spread: Pixels, width: Pixels, color: Hsla| {
                        window.paint_quad(gpui::quad(
                            ring.dilate(spread + width),
                            radius + spread + width,
                            gpui::transparent_black(),
                            width,
                            color,
                            gpui::BorderStyle::default(),
                        ));
                    };
                    outline(px(0.0), far, dim);
                    outline(px(2.0 * zoom), px(3.0 * zoom), accent.opacity(0.22));
                    outline(px(0.0), px(2.0 * zoom), accent);
                }
                card.paint(window, cx);
                if let Some((side, ring)) = pointed {
                    paint_arrow(side, place, ring.center(), zoom, fill, edge, window);
                }
            },
        );
        deferred(
            div()
                .id("guide-coach")
                .absolute()
                .inset_0()
                .size_full()
                .opacity(shown.clamp(0.0, 1.0))
                .fade_out(kit::SHEET_EXIT)
                .child(overlay.size_full()),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coach_card_stays_beside_its_target_and_inside_the_window() {
        let at = |x: f32, y: f32, w: f32, h: f32| {
            Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h)))
        };
        let room = gpui::size(px(1200.0), px(780.0));
        let card = gpui::size(px(296.0), px(100.0));
        let place = |target| coach_place(room, target, card, px(11.0));
        for (target, side) in [
            // A section of the sidebar, a toolbar button, the gear at the bottom, and the
            // view switcher against the right edge.
            (at(12.0, 400.0, 210.0, 120.0), Side::Right),
            (at(160.0, 16.0, 28.0, 28.0), Side::Below),
            (at(190.0, 740.0, 28.0, 28.0), Side::Above),
            (at(940.0, 60.0, 240.0, 28.0), Side::Below),
        ] {
            let (chosen, origin) = place(target);
            assert_eq!(chosen, side);
            let card = Bounds::new(origin, card);
            assert!(!card.intersects(&target));
            assert!(card.left() >= px(0.0) && card.right() <= room.width);
            assert!(card.top() >= px(0.0) && card.bottom() <= room.height);
        }
    }

    #[test]
    fn every_page_and_every_quoted_label_has_its_words() {
        for topic in &TOPICS {
            let steps = topic.steps.iter().enumerate();
            let steps = steps.map(|(n, step)| step_text(topic, n, step));
            for text in steps.chain(["name", "about"].map(|part| tr(topic.id, part))) {
                // A key that is missing comes back as it is.
                assert!(!text.contains('_') && !text.contains("%{"), "{text}");
            }
        }
    }

    #[test]
    fn the_coach_stops_after_the_last_step_it_can_recognise() {
        let coached = |id: &str| TOPICS.iter().find(|t| t.id == id).map(Topic::coached);
        assert_eq!(coached("vault"), Some(0));
        assert_eq!(coached("extensions"), Some(1));
        assert_eq!(coached("views"), Some(4));
    }
}
