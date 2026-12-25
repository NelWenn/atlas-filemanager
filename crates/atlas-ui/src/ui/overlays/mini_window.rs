//! Atlas drawn small: the window or one of its panes, in the colours of any theme.

use crate::ui::icons::{file_type_icon, icon, AtlasIcon};
use crate::ui::{kit, rem_px};
use atlas_model::file_entry::FileKind;
use atlas_model::settings::ViewMode;
use gpui::prelude::*;
use gpui::{div, px, App, ColorExt as _, Div, Hsla, Rems, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, ThemeRegistry};

/// Colours of the window being drawn.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    canvas: Hsla,
    card: Hsla,
    fg: Hsla,
    accent: Hsla,
    on_accent: Hsla,
}

/// Themes let the desktop through some of their surfaces; a drawing has nothing behind it.
fn solid(mut color: Hsla) -> Hsla {
    color.alpha = 1.0;
    color
}

impl Look {
    pub(crate) fn current(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            canvas: solid(theme.background),
            card: solid(theme.colors.list),
            fg: theme.foreground,
            accent: theme.accent,
            on_accent: theme.accent_foreground,
        }
    }

    /// The look of another theme; `accent` is the colour picked by hand, if any.
    pub(crate) fn of(theme: &str, accent: Option<Hsla>, cx: &App) -> Self {
        let now = Self::current(cx);
        let Some(config) = ThemeRegistry::global(cx).themes().get(theme) else {
            return now;
        };
        let read = |value: &Option<SharedString>, fallback: Hsla| {
            value
                .as_ref()
                .and_then(|hex| <Hsla as gpui_component::Colorize>::parse_hex(hex).ok())
                .map_or(fallback, solid)
        };
        let colors = &config.colors;
        let (accent, on_accent) = match accent {
            // Every theme takes it, the one on screen too: the ink that suits it is known.
            Some(accent) => (accent, now.on_accent),
            None => (
                read(&colors.primary, now.accent),
                read(&colors.primary_foreground, now.on_accent),
            ),
        };
        Self {
            canvas: read(&colors.background, now.canvas),
            card: read(&colors.list, now.card),
            fg: read(&colors.foreground, now.fg),
            accent,
            on_accent,
        }
    }

    /// The accent, and the ink that reads on it.
    pub(crate) fn accent(self) -> (Hsla, Hsla) {
        (self.accent, self.on_accent)
    }
}

/// Height of a [`mini_window`] over its width.
const MINI_RATIO: f32 = 0.65;

/// A word, too small to be read.
fn line(width: Rems, thickness: Rems, color: Hsla) -> Div {
    div()
        .flex_none()
        .w(width)
        .h(thickness)
        .rounded_full()
        .bg(color)
}

/// The whole window: places on the canvas, files on their card.
pub(crate) fn mini_window(look: Look, view: &ViewMode, width: f32) -> Div {
    // Sizes below are those of a window 160 wide.
    let s = |n: f32| rem_px(n * width / 160.0);
    let place = |name: f32, current: bool| {
        h_flex()
            .h(s(9.0))
            .px(s(4.0))
            .gap(s(3.0))
            .rounded(s(3.0))
            .when(current, |row| row.bg(look.fg.opacity(0.09)))
            .child(
                div()
                    .flex_none()
                    .size(s(4.0))
                    .rounded(s(1.25))
                    .bg(look.fg.opacity(0.42)),
            )
            .child(line(s(name), s(2.0), look.fg.opacity(0.34)))
    };
    let places = [18.0, 14.0, 21.0, 16.0, 12.0];
    let sidebar = v_flex()
        .flex_none()
        .w(s(43.0))
        .h_full()
        .px(s(4.0))
        .pt(s(6.0))
        .child(
            line(s(13.0), s(2.0), look.fg.opacity(0.2))
                .mt(s(6.0))
                .mb(s(3.0))
                .ml(s(4.0)),
        )
        .children(
            places
                .iter()
                .enumerate()
                .map(|(index, name)| place(*name, index == 0)),
        );
    h_flex()
        .flex_none()
        .items_stretch()
        .w(rem_px(width))
        .h(rem_px(width * MINI_RATIO))
        .rounded(s(9.0))
        .bg(look.canvas)
        .border_1()
        .border_color(look.fg.opacity(0.14))
        .child(sidebar)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.0))
                .my(s(4.0))
                .mr(s(4.0))
                .p(s(6.0))
                .gap(s(6.0))
                .rounded(s(6.0))
                .bg(look.card)
                .child(
                    h_flex()
                        .flex_none()
                        .h(s(6.0))
                        .gap(s(3.0))
                        .child(line(s(30.0), s(4.0), look.fg.opacity(0.7)))
                        .child(div().flex_1())
                        .child(line(s(12.0), s(6.0), look.fg.opacity(0.14)).rounded(s(2.0)))
                        .children(
                            [
                                AtlasIcon::CaptionMinimize,
                                AtlasIcon::CaptionMaximize,
                                AtlasIcon::CaptionClose,
                            ]
                            .map(|glyph| icon(glyph, 3.5 * width / 160.0, look.fg.opacity(0.5))),
                        ),
                )
                // What the margins, the toolbar and the outline leave of the height.
                .child(files(look, view, width / 160.0, 72.0 - 320.0 / width)),
        )
}

/// Both halves of a pair in one window, cut down the middle: it follows the system.
pub(crate) fn mini_pair(light: Look, dark: Look, view: &ViewMode, width: f32) -> Div {
    let half = |side: Div| {
        side.absolute()
            .top_0()
            .h_full()
            .w(gpui::relative(0.5))
            .overflow_hidden()
    };
    div()
        .relative()
        .flex_none()
        .w(rem_px(width))
        .h(rem_px(width * MINI_RATIO))
        .child(half(div().left_0()).child(mini_window(light, view, width)))
        .child(
            half(div().right_0()).child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .child(mini_window(dark, view, width)),
            ),
        )
}

/// One pane on its own.
pub(crate) fn mini_card(look: Look, view: &ViewMode, width: f32, height: f32) -> Div {
    let scale = width / 116.0;
    div()
        .flex()
        .flex_none()
        .w(rem_px(width))
        .h(rem_px(height))
        .p(rem_px(8.0 * scale))
        .rounded(rem_px(8.0))
        .bg(look.card)
        .border_1()
        .border_color(look.fg.opacity(0.12))
        .child(files(look, view, scale, (height - 2.0) / scale - 16.0))
}

/// The files of a pane, a hundred units wide and `room` high.
fn files(look: Look, view: &ViewMode, scale: f32, room: f32) -> Div {
    let s = |n: f32| rem_px(n * scale);
    // Rows are 8 high and 1 apart. None is cut at the bottom.
    let fitting = |room: f32| ((room + 1.0) / 9.0) as usize;
    // One file as a line of text: `selected` is the fill of its pill, `ink` what is on it.
    let row = |name: f32, folder: bool, selected: Option<Hsla>, details: bool| {
        let lit = selected == Some(look.accent);
        let ink = if lit { look.on_accent } else { look.fg };
        h_flex()
            .flex_none()
            .h(s(8.0))
            .px(s(3.0))
            .gap(s(3.0))
            .rounded(s(2.5))
            .when_some(selected, |row, fill| row.bg(fill))
            .child(
                div()
                    .flex_none()
                    .w(s(if folder { 5.0 } else { 4.0 }))
                    .h(s(if folder { 4.0 } else { 5.0 }))
                    .rounded(s(1.0))
                    .bg(match (lit, folder) {
                        (true, _) => look.on_accent.opacity(0.9),
                        (false, true) => gpui::rgb_to_hsla(gpui::rgb(kit::hue::BLUE)),
                        (false, false) => look.fg.opacity(0.24),
                    }),
            )
            .child(line(
                s(name),
                s(2.0),
                ink.opacity(if lit { 0.95 } else { 0.5 }),
            ))
            .when(details, |row| {
                let quiet = ink.opacity(if lit { 0.7 } else { 0.22 });
                row.child(div().flex_1())
                    .child(line(s(15.0), s(2.0), quiet))
                    .child(line(s(9.0), s(2.0), quiet))
            })
    };
    let names = [26.0, 34.0, 20.0, 30.0, 23.0, 36.0, 18.0, 28.0, 24.0, 32.0];
    let area = div()
        .flex()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .overflow_hidden();
    match view {
        ViewMode::Grid => {
            let tile = |selected: bool| {
                v_flex()
                    .flex_1()
                    .h_full()
                    .items_center()
                    .gap(s(3.0))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .w_full()
                            .items_center()
                            .justify_center()
                            .rounded(s(4.0))
                            .bg(if selected {
                                look.accent.opacity(0.18)
                            } else {
                                look.fg.opacity(0.06)
                            })
                            .child(file_type_icon(&FileKind::Dir, None, 19.0 * scale)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(s(20.0))
                            .h(s(4.0))
                            .rounded(s(1.5))
                            .map(|name| {
                                if selected {
                                    name.bg(look.accent)
                                } else {
                                    name.child(line(s(15.0), s(2.0), look.fg.opacity(0.36)))
                                }
                            }),
                    )
            };
            area.flex_col()
                .gap(s(4.0))
                .children([true, false].map(|first| {
                    h_flex()
                        .flex_1()
                        .w_full()
                        .items_stretch()
                        .gap(s(5.0))
                        .child(tile(false))
                        .child(tile(first))
                        .child(tile(false))
                }))
        }
        ViewMode::List => area.gap(s(6.0)).children([0, 5].map(|start| {
            v_flex()
                .flex_1()
                .gap(s(1.0))
                .children((0..fitting(room)).map(|index| {
                    let name = names[(index + start) % names.len()];
                    let picked = (start == 0 && index == 2).then_some(look.accent);
                    row(name * 0.85, index % 3 != 2, picked, false)
                }))
        })),
        ViewMode::Miller => {
            area.children([1usize, 3, 2].iter().enumerate().map(|(column, picked)| {
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .px(s(2.0))
                    .gap(s(1.0))
                    .when(column > 0, |list| {
                        list.border_l_1().border_color(look.fg.opacity(0.1))
                    })
                    .children((0..fitting(room).saturating_sub(column * 2)).map(|index| {
                        // The path behind is grey, only its last step carries the accent.
                        let fill = if column == 2 {
                            look.accent
                        } else {
                            look.fg.opacity(0.1)
                        };
                        let name = names[(index + column * 3) % names.len()];
                        row(
                            name * 0.4,
                            column < 2 && index % 4 != 3,
                            (index == *picked).then_some(fill),
                            false,
                        )
                    }))
            }))
        }
        // The tree lays its rows out like the detailed list.
        ViewMode::Details | ViewMode::Tree => area
            .flex_col()
            .gap(s(1.0))
            .child(
                h_flex()
                    .flex_none()
                    .h(s(6.0))
                    .px(s(3.0))
                    .gap(s(3.0))
                    .child(line(s(16.0), s(2.0), look.fg.opacity(0.26)))
                    .child(div().flex_1())
                    .child(line(s(12.0), s(2.0), look.fg.opacity(0.18)))
                    .child(line(s(9.0), s(2.0), look.fg.opacity(0.18))),
            )
            .children((0..fitting(room - 7.0)).map(|index| {
                let picked = (index == 2).then_some(look.accent);
                row(names[index % names.len()], index < 4, picked, true)
            })),
    }
}
