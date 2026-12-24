//! What the Appearance page draws: windows in miniature, accent dots, theme cards.

use super::super::{committed_theme, t, SettingDef, ACCENTS};
use super::{empty_results, scroll_page};
use crate::app::theme::paired_theme;
use crate::app::App;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit::{self, hue, Ink};
use crate::ui::rem_px;
use atlas_model::profiles::DEFAULT_THEME;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, px, size, AnyElement, Bounds,
    Canvas, Context, Corners, Div, ElementId, Hsla, MouseButton, PathBuilder, Pixels, Role,
    SharedString, Stateful, Window,
};
use gpui_component::{ActiveTheme as _, Colorize, ThemeConfig, ThemeRegistry};

/// Theme cards on a row.
const CARDS: usize = 4;
const CARD_CORNER: f32 = 8.0;

/// What a window looks like in a theme, in the few colours a miniature shows.
#[derive(Clone, Copy)]
pub(crate) struct WindowColors {
    pub dark: bool,
    ground: Hsla,
    card: Hsla,
    text: Hsla,
    accent: Hsla,
    on_accent: Hsla,
}

impl WindowColors {
    pub(crate) fn of(config: &ThemeConfig) -> Self {
        let parse = |value: &Option<SharedString>| {
            value.as_deref().and_then(|hex| Hsla::parse_hex(hex).ok())
        };
        let colors = &config.colors;
        let dark = config.mode.is_dark();
        let (paper, print) = if dark {
            (gpui::black(), gpui::white())
        } else {
            (gpui::white(), gpui::black())
        };
        let ground = parse(&colors.background).unwrap_or(paper);
        Self {
            dark,
            ground,
            card: parse(&colors.list)
                .or_else(|| parse(&colors.popover))
                .unwrap_or(ground),
            text: parse(&colors.foreground).unwrap_or(print),
            accent: parse(&colors.accent)
                .or_else(|| parse(&colors.primary))
                .unwrap_or_else(|| gpui::rgb_to_hsla(gpui::rgb(hue::BLUE))),
            on_accent: parse(&colors.accent_foreground).unwrap_or(gpui::white()),
        }
    }

    /// With the accent on screen, which may not be the theme's own.
    pub(crate) fn with_accent_in_use(self, cx: &gpui::App) -> Self {
        let theme = cx.theme();
        Self {
            accent: theme.accent,
            on_accent: theme.accent_foreground,
            ..self
        }
    }
}

/// A window in miniature: traffic lights, places on the left, files on the right.
/// Everything is measured in hundredths of its width.
fn paint_window(area: Bounds<Pixels>, look: WindowColors, radius: Pixels, window: &mut Window) {
    let unit = area.size.width / 100.0;
    let height = area.size.height / unit;
    if look.ground.alpha < 1.0 {
        // Something for a translucent window to let through.
        let (sky, dusk) = if look.dark {
            (0x35_508f, 0x7a_3f86)
        } else {
            (0xa8_c9ff, 0xf3_c6e4)
        };
        let backdrop = linear_gradient(
            135.0,
            linear_color_stop(gpui::rgb(sky), 0.0),
            linear_color_stop(gpui::rgb(dusk), 1.0),
        );
        window.paint_quad(fill(area, backdrop).corner_radii(radius));
    }
    window.paint_quad(fill(area, look.ground).corner_radii(radius));
    let mut block = |x: f32, y: f32, w: f32, h: f32, corner: f32, color: Hsla| {
        let bounds = Bounds::new(
            area.origin + point(unit * x, unit * y),
            size(unit * w, unit * h),
        );
        window.paint_quad(fill(bounds, color).corner_radii(unit * corner));
    };
    let quiet = look.text.opacity(0.2);
    for (index, width) in [15.0, 11.0, 13.0, 9.0].into_iter().enumerate() {
        let y = 10.5 + 8.0 * index as f32;
        if y + 5.0 > height {
            break;
        }
        block(5.0, y, width, 2.6, 1.3, quiet);
    }
    block(26.0, 4.0, 70.0, height - 8.0, 4.5, look.card);
    block(32.0, 10.5, 24.0, 3.2, 1.6, look.text.opacity(0.6));
    for (index, width) in [30.0, 38.0, 26.0, 34.0].into_iter().enumerate() {
        let y = 18.5 + 9.0 * index as f32;
        if y + 9.0 > height - 5.0 {
            break;
        }
        let chosen = index == 1;
        let (glyph, name) = if chosen {
            block(29.0, y, 64.0, 8.0, 2.4, look.accent);
            (look.on_accent, look.on_accent.opacity(0.9))
        } else {
            (look.accent.opacity(0.65), quiet)
        };
        block(32.0, y + 2.0, 4.6, 4.0, 1.0, glyph);
        block(40.0, y + 2.7, width, 2.6, 1.3, name);
    }
    window.paint_quad(gpui::quad(
        area,
        radius,
        gpui::transparent_black(),
        px(1.0),
        look.text.opacity(0.14),
        gpui::BorderStyle::Solid,
    ));
}

/// The miniature as an element. With `night`, its right half is the same window after dark.
pub(crate) fn window_art(
    look: WindowColors,
    night: Option<WindowColors>,
    corner: f32,
) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |area, (), window, _| {
            let radius = rem_px(corner).to_pixels(window.rem_size());
            let Some(night) = night else {
                return paint_window(area, look, radius, window);
            };
            // Side by side: one over the other, the day would show at the round corners.
            let half = size(area.size.width / 2.0, area.size.height);
            for (left, look) in [(px(0.0), look), (half.width, night)] {
                window.with_content_mask(
                    Some(gpui::ContentMask {
                        bounds: Bounds::new(area.origin + point(left, px(0.0)), half),
                        ..gpui::ContentMask::default()
                    }),
                    |window| paint_window(area, look, radius, window),
                );
            }
        },
    )
}

/// Track of a colour slider: at each place, the colour it would give.
pub(super) fn gradient_track(stops: Vec<Hsla>, outline: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |area, (), window, _| {
            let pieces = stops.len().saturating_sub(1).max(1);
            let step = area.size.width / pieces as f32;
            let round = area.size.height / 2.0;
            for (index, pair) in stops.windows(2).enumerate() {
                let &[from, to] = pair else { continue };
                let bounds = Bounds::new(
                    area.origin + point(step * index as f32, px(0.0)),
                    size(step, area.size.height),
                );
                let left = if index == 0 { round } else { px(0.0) };
                let right = if index + 1 == pieces { round } else { px(0.0) };
                let blend = linear_gradient(
                    90.0,
                    linear_color_stop(from, 0.0),
                    linear_color_stop(to, 1.0),
                );
                window.paint_quad(fill(bounds, blend).corner_radii(Corners {
                    top_left: left,
                    bottom_left: left,
                    top_right: right,
                    bottom_right: right,
                }));
            }
            // A pale colour would leave the track out of sight.
            window.paint_quad(gpui::quad(
                area,
                round,
                gpui::transparent_black(),
                px(1.0),
                outline,
                gpui::BorderStyle::Solid,
            ));
        },
    )
    .w_full()
    .h(rem_px(6.0))
}

/// Every hue in a circle: the sign for a colour of one's own.
fn hue_wheel() -> Canvas<()> {
    const SLICES: u8 = 36;
    canvas(
        |_, _, _| {},
        |area, (), window, _| {
            let (center, radius) = (area.center(), area.size.width / 2.0);
            let rim = |slice: f32| {
                let angle = slice / f32::from(SLICES) * std::f32::consts::TAU;
                center + point(radius * angle.cos(), radius * angle.sin())
            };
            for slice in 0..SLICES {
                let at = f32::from(slice);
                let mut path = PathBuilder::fill();
                // A hair wider than its share, so no seam shows.
                path.add_polygon(&[center, rim(at - 0.1), rim(at + 1.1)], true);
                if let Ok(path) = path.build() {
                    window.paint_path(path, gpui::hsla(at / f32::from(SLICES), 0.9, 0.6, 1.0));
                }
            }
        },
    )
}

/// Ring around the chosen one of a few pictures, a little apart from it.
pub(crate) fn ring(id: impl Into<ElementId>, color: Hsla, corner: f32) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .p(rem_px(2.0))
        .rounded(rem_px(corner + 4.0))
        .border_2()
        .border_color(color)
        .transitions(|t| t.border_color(gpui::millis(120)))
}

/// Card next to `at`, on rows of [`CARDS`]. The light themes come first and end their
/// last row early.
fn step(at: usize, dx: isize, dy: isize, light: usize, count: usize) -> usize {
    if dx != 0 {
        return at.saturating_add_signed(dx).min(count.saturating_sub(1));
    }
    let row_of = |at: usize| {
        let (start, end) = if at < light {
            (0, light)
        } else {
            (light, count)
        };
        let first = start + (at - start) / CARDS * CARDS;
        (first, (first + CARDS).min(end))
    };
    let (first, end) = row_of(at);
    let (first_there, end_there) = if dy > 0 && end < count {
        row_of(end)
    } else if dy < 0 && first > 0 {
        row_of(first - 1)
    } else {
        return at;
    };
    (first_there + at - first).min(end_there - 1)
}

impl App {
    /// How a theme of the registry looks, if it is there.
    pub(crate) fn window_colors(name: &str, cx: &gpui::App) -> Option<WindowColors> {
        let config = ThemeRegistry::global(cx).themes().get(name)?;
        Some(WindowColors::of(config))
    }

    /// Auto, Light and Dark as three small windows, in the theme in use.
    pub(super) fn settings_looks(
        &self,
        def: &'static SettingDef,
        labels: &[SharedString],
        picked: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let theme = if self.theme_has_one_look() {
            DEFAULT_THEME
        } else {
            committed_theme(self)
        };
        let look = |dark: bool| {
            Self::window_colors(paired_theme(theme, dark), cx)
                .map(|colors| colors.with_accent_in_use(cx))
        };
        let (Some(day), Some(night)) = (look(false), look(true)) else {
            return div().into_any_element();
        };
        let looks = [(day, Some(night)), (day, None), (night, None)];
        div()
            .flex()
            .gap(rem_px(10.0))
            .py(rem_px(5.0))
            // The last picture, not its ring, ends where the other controls do.
            .mr(rem_px(-4.0))
            .children(labels.iter().zip(looks).enumerate().map(
                |(index, (label, (look, night)))| {
                    let on = index == picked;
                    let id = SharedString::from(format!("sp-row-{}-{index}", def.id));
                    div()
                        .id(id.clone())
                        .accessibility_id(id)
                        .role(Role::RadioButton)
                        .aria_label(label.clone())
                        .aria_selected(on)
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(rem_px(3.0))
                        .child(
                            ring("ring", accent_if(on, ink), 7.0).child(
                                window_art(look, night, 7.0).w(rem_px(78.0)).h(rem_px(50.0)),
                            ),
                        )
                        .child(
                            div()
                                .text_size(rem_px(12.0))
                                .line_height(rem_px(16.0))
                                .text_color(if on { ink.fg } else { ink.muted })
                                .child(label.clone()),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, _, _, cx| {
                                cx.stop_propagation();
                                app.settings_choose(def, index, cx);
                            }),
                        )
                },
            ))
            .into_any_element()
    }

    /// The accent colours as dots: the theme's own, the presets, one's own.
    pub(super) fn settings_accents(
        &self,
        def: &'static SettingDef,
        labels: &[SharedString],
        picked: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let (own, on_own) = Self::window_colors(committed_theme(self), cx)
            .map_or((ink.accent, gpui::white()), |colors| {
                (colors.accent, colors.on_accent)
            });
        let dots = labels.iter().enumerate().map(|(index, label)| {
            let disc = div()
                .flex()
                .items_center()
                .justify_center()
                .size(rem_px(16.0))
                .rounded_full();
            let preset = index.checked_sub(1).and_then(|index| ACCENTS.get(index));
            let disc = match preset {
                Some((hue, _)) => disc.bg(gpui::rgb(*hue)),
                None if index == 0 => disc.bg(own).child(icon(AtlasIcon::Palette, 11.0, on_own)),
                None => disc
                    .child(hue_wheel().size_full())
                    .when(index == picked, |disc| {
                        disc.relative().child(
                            div()
                                .absolute()
                                .inset(rem_px(3.5))
                                .rounded_full()
                                .border_1()
                                .border_color(gpui::white())
                                .bg(ink.accent),
                        )
                    }),
            };
            let id = SharedString::from(format!("sp-row-{}-{index}", def.id));
            let name = label.clone();
            ring(id.clone(), accent_if(index == picked, ink), 8.0)
                .rounded_full()
                .accessibility_id(id)
                .role(Role::RadioButton)
                .aria_label(label.clone())
                .aria_selected(index == picked)
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(name.clone()).build(window, cx)
                })
                .child(disc)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.settings_choose(def, index, cx);
                    }),
                )
        });
        div()
            .flex()
            .gap(rem_px(1.0))
            .mr(rem_px(-4.0))
            .children(dots)
            .into_any_element()
    }

    // ── themes ──────────────────────────────────────────────────────────────

    pub(super) fn settings_theme_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(drill) = &self.settings_ui.drill else {
            return div().into_any_element();
        };
        if drill.shown.is_empty() {
            let query = drill.input.as_ref().map(|input| input.read(cx).value());
            return empty_results(query.unwrap_or_default().trim(), cx);
        }
        let light = self.settings_light_themes();
        let mut content = div().flex().flex_col().gap(rem_px(20.0));
        for (heading, cards) in [
            ("sp_themes_light", 0..light),
            ("sp_themes_dark", light..drill.shown.len()),
        ] {
            if cards.is_empty() {
                continue;
            }
            let grid = div()
                .grid()
                .grid_cols(CARDS as u16)
                .gap_x(rem_px(10.0))
                .gap_y(rem_px(14.0))
                // The rings, not the pictures, reach past the edges of the page.
                .mx(rem_px(-4.0))
                .children(cards.filter_map(|index| self.settings_theme_card(index, cx)));
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rem_px(6.0))
                    .child(kit::field_label(t(heading), cx))
                    .child(grid),
            );
        }
        scroll_page(
            "settings-themes",
            &self.settings_ui.page_scroll,
            content,
            cx,
        )
    }

    /// How many of the themes shown are light; they come first.
    fn settings_light_themes(&self) -> usize {
        self.settings_ui.drill.as_ref().map_or(0, |drill| {
            (0..drill.shown.len())
                .filter_map(|index| drill.option(index)?.window)
                .filter(|look| !look.dark)
                .count()
        })
    }

    fn settings_theme_card(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ink = kit::ink(cx);
        let drill = self.settings_ui.drill.as_ref()?;
        let option = drill.option(index)?;
        let on = option.id == committed_theme(self);
        let near = drill.selected == index;
        let color = if on || !near {
            accent_if(on, ink)
        } else {
            ink.fg.opacity(0.24)
        };
        let id = SharedString::from(format!("sp-opt-{index}"));
        Some(
            div()
                .id(id.clone())
                .accessibility_id(id)
                .role(Role::ListBoxOption)
                .aria_label(option.label.clone())
                .aria_selected(on)
                .flex()
                .flex_col()
                .items_center()
                .min_w(px(0.0))
                .gap(rem_px(3.0))
                .child(
                    ring("ring", color, CARD_CORNER)
                        .w_full()
                        .children(self.settings_reveal(near, true))
                        .child(
                            window_art(option.window?, None, CARD_CORNER)
                                .w_full()
                                .h(rem_px(84.0)),
                        ),
                )
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_size(rem_px(12.0))
                        .line_height(rem_px(16.0))
                        .text_color(if on || near { ink.fg } else { ink.muted })
                        .child(option.label.clone()),
                )
                .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                    if *hovered {
                        app.settings_highlight(index, cx);
                    } else {
                        app.settings_leave_theme(index, cx);
                    }
                }))
                .on_click(cx.listener(move |app, _, _, cx| app.settings_pick(index, cx)))
                .into_any_element(),
        )
    }

    /// The pointer left the card it was trying on: back to the theme in use.
    fn settings_leave_theme(&mut self, index: usize, cx: &mut Context<Self>) {
        let used = committed_theme(self).to_owned();
        let Some(drill) = &mut self.settings_ui.drill else {
            return;
        };
        if drill.selected != index {
            return;
        }
        let at_home = (0..drill.shown.len())
            .find(|index| drill.option(*index).is_some_and(|theme| theme.id == used));
        if let Some(at_home) = at_home {
            drill.selected = at_home;
        }
        self.settings_preview_soon(false, cx);
        self.settings_refresh(cx);
    }

    pub(super) fn settings_step_theme(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        let light = self.settings_light_themes();
        let Some(drill) = &self.settings_ui.drill else {
            return;
        };
        if drill.shown.is_empty() {
            return;
        }
        let next = step(drill.selected, dx, dy, light, drill.shown.len());
        self.settings_ui.reveal = true;
        self.settings_highlight(next, cx);
    }
}

pub(crate) fn accent_if(on: bool, ink: Ink) -> Hsla {
    ink.accent.opacity(if on { 1.0 } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_walk_the_cards_across_both_sections() {
        // Six light themes (4 + 2), then nine dark ones (4 + 4 + 1).
        let go = |at, dx, dy| step(at, dx, dy, 6, 15);
        assert_eq!(go(0, -1, 0), 0);
        assert_eq!(go(5, 1, 0), 6);
        assert_eq!(go(14, 1, 0), 14);
        assert_eq!(go(3, 0, -1), 3);
        assert_eq!(go(3, 0, 1), 5, "the second row is shorter");
        assert_eq!(go(5, 0, 1), 7);
        assert_eq!(go(8, 0, -1), 5);
        assert_eq!(go(13, 0, 1), 14);
        assert_eq!(go(14, 0, 1), 14);
        // A search can leave only one kind.
        assert_eq!(step(0, 0, 1, 0, 5), 4);
        assert_eq!(step(2, 0, -1, 3, 3), 2);
    }
}
