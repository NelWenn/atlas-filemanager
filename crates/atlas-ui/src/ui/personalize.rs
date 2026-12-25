//! What makes Atlas one's own: light or dark, a theme, an accent, an icon, a face. The pieces
//! the installer, the welcome and the settings share: functions of plain values, which say what
//! was chosen and change nothing themselves.

use crate::app::theme::{has_two_looks, paired_theme, shown_theme, theme_families, theme_family};
use crate::app_icon;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit::{self, hue};
use crate::ui::overlays::mini_window::{mini_pair, mini_window, Look};
use crate::ui::rem_px;
use crate::ui::settings_palette::theme_label;
use atlas_model::profiles::DEFAULT_THEME;
use atlas_model::settings::{Appearance, Settings, ViewMode};
use gpui::prelude::*;
use gpui::{
    canvas, div, point, px, App, Canvas, ColorExt as _, Div, FontWeight, Hsla, KeyDownEvent,
    MouseButton, PathBuilder, RenderImage, SharedString, Stateful, Window,
};
use gpui_component::button::Button;
use gpui_component::{
    h_flex, v_flex, ActiveTheme as _, Colorize as _, Sizable as _, ThemeRegistry,
};
use std::future::Future;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Told what was chosen.
pub(crate) type Choose<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// Light, dark or like the system. The position of a choice is its digit key.
pub(crate) const LOOKS: [(Appearance, &str); 3] = [
    (Appearance::Auto, "sp_appearance_auto"),
    (Appearance::Light, "sp_appearance_light"),
    (Appearance::Dark, "sp_appearance_dark"),
];

/// The colours offered for the accent, the icon and the profiles, with their names.
pub(crate) const HUES: [(u32, &str); 8] = [
    (hue::BLUE, "sp_accent_blue"),
    (hue::PURPLE, "sp_accent_purple"),
    (hue::PINK, "sp_accent_pink"),
    (hue::RED, "sp_accent_red"),
    (hue::ORANGE, "sp_accent_orange"),
    (hue::GREEN, "sp_accent_green"),
    (hue::TEAL, "sp_accent_teal"),
    (hue::GRAY, "sp_accent_graphite"),
];

fn t(key: &str) -> SharedString {
    rust_i18n::t!(key).to_string().into()
}

/// Title and a line or two of text, centred.
pub(crate) fn heading(title: &str, text: &str, cx: &App) -> Div {
    v_flex()
        .flex_none()
        .items_center()
        .gap(rem_px(6.0))
        .text_center()
        .child(
            div()
                .text_size(rem_px(22.0))
                .line_height(rem_px(28.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(t(title)),
        )
        .child(kit::dialog_text(t(text), cx).max_w(rem_px(420.0)))
}

/// One of `count` choices, `columns` to a row: Tab goes from one to the next, and the arrows
/// choose on their way.
fn choice(
    item: Stateful<Div>,
    (index, count, columns): (usize, usize, usize),
    label: SharedString,
    on: bool,
    pick: Choose<usize>,
) -> Stateful<Div> {
    let walk = pick.clone();
    item.role(gpui::Role::RadioButton)
        .aria_label(label)
        .aria_selected(on)
        .aria_position_in_set(index + 1)
        .aria_size_of_set(count)
        .tab_index(0)
        // A click leaves the keyboard where it is, as on a button.
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| pick(index, window, cx))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let (forward, by) = match event.keystroke.key.as_str() {
                "right" => (true, 1),
                "left" => (false, 1),
                "down" => (true, columns),
                "up" => (false, columns),
                _ => return,
            };
            if event.keystroke.modifiers.modified() {
                return;
            }
            cx.stop_propagation();
            let next = if forward {
                Some(index + by).filter(|next| *next < count)
            } else {
                index.checked_sub(by)
            };
            let Some(next) = next else {
                return;
            };
            for _ in 0..by {
                if forward {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
            }
            walk(next, window, cx);
        })
}

/// Pictures to choose from, `columns` to a row, each over its name.
pub(crate) fn pictures(
    id: &'static str,
    items: Vec<(Div, SharedString)>,
    radius: f32,
    chosen: Option<usize>,
    columns: usize,
    pick: Choose<usize>,
    cx: &App,
) -> Div {
    let halo = cx.theme().accent.opacity(0.3);
    let count = items.len();
    let items = items.into_iter().enumerate().map(|(index, (art, label))| {
        let on = chosen == Some(index);
        let item = v_flex()
            .id((id, index))
            .group("picture")
            .items_center()
            .gap(rem_px(6.0))
            .rounded(rem_px(radius))
            .focus_visible(move |item| item.ring(px(3.0)).ring_color(halo))
            .child(
                kit::ring("ring", on, cx)
                    .rounded(rem_px(radius))
                    .when(!on, |ring| {
                        ring.group_hover("picture", move |ring| ring.border_color(halo))
                    })
                    .child(art),
            )
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .line_height(rem_px(18.0))
                    .font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(label.clone()),
            );
        choice(item, (index, count, columns), label, on, pick.clone())
    });
    div().grid().grid_cols(columns as u16).children(items)
}

/// The accent chosen by hand, if there is one.
pub(crate) fn accent(settings: &Settings) -> Option<Hsla> {
    Hsla::parse_hex(settings.accent_override.as_deref()?).ok()
}

/// Which of [`LOOKS`] is in use: a theme without a counterpart is what it is.
pub(crate) fn look_position(theme: &str, settings: &Settings, cx: &App) -> usize {
    let look = match cx.theme().mode.is_dark() {
        _ if has_two_looks(theme) => settings.appearance,
        true => Appearance::Dark,
        false => Appearance::Light,
    };
    let mut looks = LOOKS.iter();
    looks.position(|(other, _)| *other == look).unwrap_or(0)
}

/// Auto, Light and Dark as windows in the theme in use.
pub(crate) fn looks(
    theme: &str,
    settings: &Settings,
    width: f32,
    pick: Choose<Appearance>,
    cx: &App,
) -> Div {
    let name = if has_two_looks(theme) {
        theme
    } else {
        DEFAULT_THEME
    };
    let look = |dark: bool| Look::of(paired_theme(name, dark), accent(settings), cx);
    let (light, dark) = (look(false), look(true));
    let windows = LOOKS.map(|(appearance, label)| {
        let art = match appearance {
            Appearance::Auto => mini_pair(light, dark, &ViewMode::Grid, width),
            Appearance::Light => mini_window(light, &ViewMode::Grid, width),
            Appearance::Dark => mini_window(dark, &ViewMode::Grid, width),
        };
        (art, t(label))
    });
    let pick: Choose<usize> = Rc::new(move |index, window, cx| pick(LOOKS[index].0, window, cx));
    let chosen = look_position(theme, settings, cx);
    pictures("look", windows.into(), 14.0, Some(chosen), 3, pick, cx).gap(rem_px(14.0))
}

/// The themes offered at a glance, each family once, in the mode in use.
pub(crate) fn theme_names(cx: &App) -> Vec<String> {
    let themes = ThemeRegistry::global(cx).sorted_themes();
    let names: Vec<&str> = themes.iter().map(|theme| theme.name.as_ref()).collect();
    let families = theme_families(&names, cx.theme().mode.is_dark());
    families.into_iter().map(str::to_owned).collect()
}

/// These themes as windows.
pub(crate) fn themes(
    theme: &str,
    settings: &Settings,
    width: f32,
    columns: usize,
    pick: Choose<String>,
    cx: &App,
) -> Div {
    let names = theme_names(cx);
    let shown = theme_family(shown_theme(theme, cx.theme().mode.is_dark()));
    let chosen = names.iter().position(|name| theme_family(name) == shown);
    let windows = names.iter().map(|name| {
        let look = Look::of(name, accent(settings), cx);
        let art = mini_window(look, &ViewMode::Grid, width);
        (art, theme_label(theme_family(name)))
    });
    let windows = windows.collect();
    let pick: Choose<usize> = Rc::new(move |index, window, cx| {
        if let Some(name) = names.get(index) {
            pick(name.clone(), window, cx);
        }
    });
    pictures("theme", windows, 12.0, chosen, columns, pick, cx)
        .gap_x(rem_px(10.0))
        .gap_y(rem_px(12.0))
}

/// One colour of a row.
pub(crate) enum Dot {
    Plain(Hsla),
    /// Follows another colour, with the ink that reads on it.
    Linked(Hsla, Hsla),
    /// One's own: every hue, around the one that was mixed.
    Mixed(Hsla),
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

/// Colours in a row, named under the pointer.
pub(crate) fn dots(
    id: &str,
    dots: Vec<(Dot, SharedString)>,
    chosen: usize,
    pick: Choose<usize>,
    cx: &App,
) -> Div {
    let count = dots.len();
    let dots = dots.into_iter().enumerate().map(|(index, (dot, label))| {
        let on = index == chosen;
        let color = match dot {
            Dot::Plain(color) | Dot::Linked(color, _) => color,
            Dot::Mixed(_) => gpui::transparent_black(),
        };
        let mark = match dot {
            Dot::Plain(_) => None,
            Dot::Linked(_, ink) => Some(icon(AtlasIcon::Palette, 11.0, ink).into_any_element()),
            Dot::Mixed(own) => {
                let own = div()
                    .absolute()
                    .inset(rem_px(3.5))
                    .rounded_full()
                    .border_1()
                    .border_color(gpui::white())
                    .bg(own);
                let wheel = div().relative().size_full().child(hue_wheel().size_full());
                Some(wheel.when(on, |wheel| wheel.child(own)).into_any_element())
            }
        };
        let id = SharedString::from(format!("{id}-{index}"));
        let name = label.clone();
        let dot = kit::swatch(id.clone(), color, on, cx)
            .accessibility_id(id)
            .relative()
            .children(mark.map(|mark| {
                div()
                    .absolute()
                    .inset(rem_px(3.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mark)
            }))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(name.clone()).build(window, cx)
            });
        choice(dot, (index, count, count), label, on, pick.clone())
    });
    h_flex().flex_wrap().gap(rem_px(4.0)).children(dots)
}

/// `first`, then our hues. A colour mixed in the settings stays at the end while it is in use.
/// What is chosen is what the settings keep.
fn colors(
    id: &str,
    first: Vec<(Option<&str>, Dot, &str)>,
    chosen: Option<&str>,
    pick: Choose<Option<String>>,
    cx: &App,
) -> Div {
    let own = first
        .into_iter()
        .map(|(value, dot, label)| (value.map(str::to_owned), dot, label));
    let hues = HUES.map(|(hue, label)| {
        let dot = Dot::Plain(kit::rgb(hue));
        (Some(format!("#{hue:06X}")), dot, label)
    });
    let (mut values, mut row) = (Vec::new(), Vec::new());
    for (value, dot, label) in own.chain(hues) {
        values.push(value);
        row.push((dot, t(label)));
    }
    let at = values.iter().position(|value| match (value, chosen) {
        (Some(value), Some(chosen)) => value.eq_ignore_ascii_case(chosen),
        (value, chosen) => value.is_none() && chosen.is_none(),
    });
    let at = at.unwrap_or_else(|| {
        let mixed = chosen.and_then(|code| Hsla::parse_hex(code).ok());
        mixed.map_or(0, |color| {
            values.push(chosen.map(str::to_owned));
            row.push((Dot::Mixed(color), t("sp_accent_custom")));
            row.len() - 1
        })
    });
    let pick: Choose<usize> = Rc::new(move |index, window, cx| {
        if let Some(value) = values.get(index) {
            pick(value.clone(), window, cx);
        }
    });
    dots(id, row, at, pick, cx)
}

/// The accents: the theme's own, which is no choice at all, then the hues.
pub(crate) fn accents(
    theme: &str,
    settings: &Settings,
    pick: Choose<Option<String>>,
    cx: &App,
) -> Div {
    let theme = shown_theme(theme, cx.theme().mode.is_dark());
    let (own, ink) = Look::of(theme, None, cx).accent();
    let first = vec![(None, Dot::Linked(own, ink), "sp_accent_theme")];
    let chosen = settings.accent_override.as_deref();
    colors("accent", first, chosen, pick, cx)
}

/// The colours of the icon: its yellow, the accent, then the hues.
pub(crate) fn icon_colors(settings: &Settings, pick: Choose<Option<String>>, cx: &App) -> Div {
    let chosen = settings.app_icon_color.as_deref();
    colors("icon-color", icon_dots(cx).into(), chosen, pick, cx)
}

/// What only the icon offers, before the hues.
pub(crate) fn icon_dots(cx: &App) -> [(Option<&'static str>, Dot, &'static str); 2] {
    let theme = cx.theme();
    let accent = Dot::Linked(theme.accent, theme.accent_foreground);
    [
        (
            None,
            Dot::Plain(kit::rgb(app_icon::NATURAL)),
            "app_icon_natural",
        ),
        (Some(app_icon::ACCENT), accent, "app_icon_accent"),
    ]
}

/// The colours of a profile.
pub(crate) fn profile_colors(chosen: Option<u32>, pick: Choose<u32>, cx: &App) -> Div {
    let row = HUES.map(|(hue, label)| (Dot::Plain(kit::rgb(hue)), t(label)));
    let at = HUES.iter().position(|(hue, _)| Some(*hue) == chosen);
    let pick: Choose<usize> = Rc::new(move |index, window, cx| pick(HUES[index].0, window, cx));
    dots(
        "profile-color",
        row.into(),
        at.unwrap_or(HUES.len()),
        pick,
        cx,
    )
}

/// The icons Atlas can wear, bare, in the colour chosen. With `columns` they stand in a grid
/// over their names; without, on one line that wraps.
pub(crate) fn icons(
    settings: &Settings,
    size: f32,
    columns: Option<usize>,
    pick: Choose<&'static str>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let ink = kit::ink(cx);
    let accent = cx.theme().accent;
    let color = app_icon::color(settings, accent);
    let chosen = app_icon::position(&settings.app_icon);
    let count = app_icon::ICONS.len();
    let pick: Choose<usize> =
        Rc::new(move |index, window, cx| pick(app_icon::ICONS[index].id, window, cx));
    let mut row = match columns {
        Some(columns) => div().grid().grid_cols(columns as u16),
        None => div().flex().flex_wrap(),
    };
    for (index, app_icon::AppIcon { id, label, .. }) in app_icon::ICONS.iter().enumerate() {
        let on = index == chosen;
        let name = t(label);
        let hint = name.clone();
        let item = v_flex()
            .id(("app-icon", index))
            .accessibility_id(SharedString::from(format!("app-icon-{id}")))
            .items_center()
            .p(rem_px(size / 8.0))
            .rounded(rem_px(10.0))
            // As Windows marks a chosen file: a tint behind it, and nothing around it.
            .bg(accent.opacity(if on { 0.18 } else { 0.0 }))
            .transitions(|t| t.bg(gpui::millis(150)))
            .when(!on, |item| item.hover(move |item| item.bg(ink.hover)))
            .focus_visible(move |item| item.ring(px(2.0)).ring_color(accent))
            .child(app_icon::picture(id, color, size, window, cx))
            .map(|item| match columns {
                Some(_) => item.gap(rem_px(4.0)).child(
                    div()
                        .line_height(rem_px(18.0))
                        .font_weight(if on {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(name.clone()),
                ),
                None => item.tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(hint.clone()).build(window, cx)
                }),
            });
        let place = (index, count, columns.unwrap_or(count));
        row = row.child(choice(item, place, name, on, pick.clone()));
    }
    match columns {
        Some(_) => row.gap(rem_px(4.0)),
        // The drawings start and end with the line, whose margins the tint may cross.
        None => row.gap(rem_px(12.0)).mx(rem_px(size / -8.0)),
    }
}

// ── the face of a profile ───────────────────────────────────────────────────

/// Edge of the pictures kept for the avatars.
const FACE: u32 = 256;

/// First letter of a name.
fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "A".into(), |c| c.to_uppercase().collect())
}

/// The middle of a picture, upright, as a square.
fn square(path: &Path, edge: u32) -> Option<image::RgbaImage> {
    use image::ImageDecoder as _;
    let file = image::ImageReader::open(path).ok()?;
    let mut file = file.with_guessed_format().ok()?.into_decoder().ok()?;
    let turned = file.orientation().ok()?;
    let mut art = image::DynamicImage::from_decoder(file).ok()?;
    art.apply_orientation(turned);
    let art = art.resize_to_fill(edge, edge, image::imageops::FilterType::Lanczos3);
    Some(art.into_rgba8())
}

/// A picture read and cut away from the main thread, for exactly the pixels it covers.
struct Face;

impl gpui::Asset for Face {
    type Source = (PathBuf, u32);
    type Output = Option<Arc<RenderImage>>;

    fn load(
        (path, edge): Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            let mut art = square(&path, edge)?;
            for pixel in art.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(art)])))
        }
    }
}

/// The round face of a profile: its picture, or the first letter of its name on its colour
/// (the accent until one is chosen).
pub(crate) fn avatar(
    name: &str,
    color: Option<Hsla>,
    picture: Option<PathBuf>,
    size: f32,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let edge = f32::from(crate::ui::rem_px_abs(size, window)) * window.scale_factor();
    let face = picture.and_then(|path| {
        window
            .use_asset::<Face>(&(path, edge.round().max(1.0) as u32), cx)
            .flatten()
    });
    let theme = cx.theme();
    let round = div().flex_none().size(rem_px(size)).rounded_full();
    if let Some(face) = face {
        return round.child(gpui::img(face).size_full().rounded_full());
    }
    round
        .flex()
        .items_center()
        .justify_center()
        .bg(color.unwrap_or(theme.accent))
        .text_color(color.map_or(theme.accent_foreground, |_| gpui::white()))
        .text_size(rem_px(size * 0.42 + 2.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initial(name))
}

fn faces() -> PathBuf {
    atlas_core::util::config::config_dir().join("avatars")
}

/// Where the picture a profile names is. Only ever inside our own folder.
pub(crate) fn picture_path(name: &str) -> Option<PathBuf> {
    Some(faces().join(Path::new(name).file_name()?))
}

/// Keep a square copy of a picture for the avatars, and return the name it has there. `None` if
/// it cannot be read. Reaches the disk: not on the main thread.
#[allow(clippy::disallowed_methods)] // reason: runs on a worker thread, as said above
pub(crate) fn import_picture(path: &Path) -> Option<String> {
    let art = square(path, FACE)?;
    // A name of its own for each picture: what is on screen is remembered by its path.
    let mut content = std::hash::DefaultHasher::new();
    art.as_raw().hash(&mut content);
    let name = format!("{:016x}.png", content.finish());
    std::fs::create_dir_all(faces()).ok()?;
    art.save(faces().join(&name)).ok()?;
    Some(name)
}

/// Where a new picture comes from.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Picture {
    /// A file still to be asked for.
    Ask,
    File(PathBuf),
    None,
}

/// Ask for a picture with the system's own dialog.
pub(crate) async fn ask_picture() -> Option<PathBuf> {
    let kinds = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico"];
    let dialog = rfd::AsyncFileDialog::new().add_filter(t("profile_picture_files"), &kinds);
    let file = dialog.pick_file().await?;
    Some(file.path().to_path_buf())
}

/// The picture of the Windows account. Finding it may ask a company's network.
struct AccountPicture;

impl gpui::Asset for AccountPicture {
    type Source = ();
    type Output = Option<PathBuf>;

    fn load((): (), _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async {
            #[cfg(windows)]
            return atlas_win_space::account::picture();
            #[cfg(not(windows))]
            None
        }
    }
}

/// Where a picture can come from, with the words for it: from the account when it has one, from
/// nowhere when there is one to remove.
pub(crate) fn picture_choices(
    has: bool,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(Picture, &'static str)> {
    let account = window.use_asset::<AccountPicture>(&(), cx).flatten();
    let account = account.map(|path| (Picture::File(path), "profile_picture_account"));
    let none = has.then_some((Picture::None, "profile_picture_remove"));
    let ask = (Picture::Ask, "profile_picture_choose");
    [Some(ask), account, none].into_iter().flatten().collect()
}

/// The [`picture_choices`] as buttons; `reached` is the one the arrows are on, where Tab does
/// not go.
pub(crate) fn picture_buttons(
    choices: Vec<(Picture, &'static str)>,
    reached: Option<usize>,
    pick: Choose<Picture>,
    cx: &App,
) -> Div {
    let last = choices.len().saturating_sub(1);
    let reached = reached.map(|at| at.min(last));
    let buttons = choices.into_iter().enumerate().map(|(index, (from, key))| {
        let pick = pick.clone();
        let button = Button::new(key)
            .small()
            .label(t(key))
            .on_click(move |_, window, cx| pick(from.clone(), window, cx));
        kit::ringed(button, reached == Some(index), cx)
    });
    h_flex().flex_wrap().gap(rem_px(8.0)).children(buttons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_initial_skips_symbols_and_uppercases() {
        assert_eq!(initial("work"), "W");
        assert_eq!(initial("  #ñandú"), "Ñ");
        assert_eq!(initial("—"), "A");
    }

    #[test]
    fn a_picture_is_cut_to_the_square_in_its_middle() {
        let path = std::env::temp_dir().join(format!("atlas-face-{}.png", std::process::id()));
        let wide = image::RgbaImage::from_fn(600, 200, |x, _| {
            image::Rgba(if (200..400).contains(&x) {
                [0, 200, 0, 255]
            } else {
                [200, 0, 0, 255]
            })
        });
        wide.save(&path).unwrap();
        let face = square(&path, FACE);
        std::fs::remove_file(&path).unwrap();
        let face = face.unwrap();
        assert_eq!(face.dimensions(), (FACE, FACE));
        assert_eq!(face.get_pixel(FACE / 2, 10).0, [0, 200, 0, 255]);
        assert_eq!(square(&path, FACE), None, "a missing file is no picture");
    }

    #[test]
    fn a_saved_picture_never_leads_out_of_our_folder() {
        assert_eq!(picture_path("a.png"), Some(faces().join("a.png")));
        assert_eq!(picture_path("../../a.png"), Some(faces().join("a.png")));
        assert_eq!(picture_path(".."), None);
    }
}
