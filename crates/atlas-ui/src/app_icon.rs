//! The icon Atlas wears: the one it came with, or a drawing in the manner of the folders of
//! Windows, in its own yellow or any other colour. The app draws them itself: for the screen at
//! the exact size they are shown, and as `.ico` files for the taskbar and the shortcuts.

use crate::app::icon_loader::texture_of;
use crate::ui::{kit, rem_px, rem_px_abs};
use atlas_model::settings::Settings;
use gpui::prelude::*;
use gpui::{div, Div, Hsla, RenderImage, Window};
use gpui_component::{ActiveTheme as _, Colorize as _};
use image::imageops::FilterType;
use lru::LruCache;
use resvg::tiny_skia::{IntSize, Pixmap, Transform};
use std::cell::RefCell;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) struct AppIcon {
    pub id: &'static str,
    /// i18n key.
    pub label: &'static str,
    /// The drawing for more than 32 pixels, then the one for 32 and less. The original icon is
    /// a picture and has none.
    art: Option<[&'static str; 2]>,
}

macro_rules! drawn {
    ($id:literal) => {
        AppIcon {
            id: $id,
            label: concat!("app_icon_", $id),
            art: Some([
                include_str!(concat!("../assets/icons/app/", $id, ".svg")),
                include_str!(concat!("../assets/icons/app/", $id, "-small.svg")),
            ]),
        }
    };
}

pub(crate) static ICONS: [AppIcon; 8] = [
    AppIcon {
        id: "atlas",
        label: "app_icon_atlas",
        art: None,
    },
    drawn!("folder"),
    drawn!("open"),
    drawn!("tabs"),
    drawn!("compass"),
    drawn!("globe"),
    drawn!("drawer"),
    drawn!("map"),
];

/// Edges of the pictures of an `.ico` file: every size Windows asks for, up to 200 % scaling.
const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

/// The five shades of a folder in the drawings: its back, that back in shadow, its front from
/// top to bottom, and the lit edge.
const SHADES: [&str; 5] = ["#F2A520", "#D88210", "#FFE08C", "#FFC234", "#FFF1C6"];

/// What [`Settings::app_icon_color`] says to follow the accent.
pub(crate) const ACCENT: &str = "accent";

/// A saved choice may come from a later version.
fn find(id: &str) -> &'static AppIcon {
    ICONS.iter().find(|icon| icon.id == id).unwrap_or(&ICONS[0])
}

/// Where the icon is among [`ICONS`].
pub(crate) fn position(id: &str) -> usize {
    ICONS.iter().position(|icon| icon.id == id).unwrap_or(0)
}

/// The yellow of the drawings, as it looks from afar.
pub(crate) const NATURAL: u32 = 0xffc234;

/// Whether part of the icon is a folder, which can be of any colour.
pub(crate) fn takes_color(id: &str) -> bool {
    let art = find(id).art;
    art.is_some_and(|[large, _]| large.contains(SHADES[0]))
}

/// The colour chosen for the icons that take one; `None` is their own yellow.
pub(crate) fn color(settings: &Settings, accent: Hsla) -> Option<Hsla> {
    match settings.app_icon_color.as_deref()? {
        ACCENT => Some(accent),
        hex => Hsla::parse_hex(hex).ok(),
    }
}

/// [`SHADES`] made out of another colour. They stay as vivid as it is. One nearly white or
/// nearly black is brought back to where the folds of the folder still show.
fn shades(color: u32) -> [String; 5] {
    let color = kit::rgb(color);
    let hue = color.hue.into_positive_degrees() / 360.0;
    let base = color.lightness.clamp(0.26, 0.74);
    let shade = |lightness: f32| {
        let shade = gpui::hsla(hue, color.saturation, lightness, 1.0);
        format!("#{:06X}", kit::hex(shade))
    };
    let lit = |share: f32| shade(base + (1.0 - base) * share);
    [
        shade(base * 0.86),
        shade(base * 0.68),
        lit(0.34),
        lit(0.06),
        lit(0.72),
    ]
}

fn draw(id: &str, color: Option<u32>, edge: u32) -> Option<Pixmap> {
    let Some(art) = find(id).art else {
        return original(edge);
    };
    let mut svg = art[usize::from(edge <= 32)].to_owned();
    if let Some(color) = color {
        for (from, to) in SHADES.iter().zip(shades(color)) {
            svg = svg.replace(from, &to);
        }
    }
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixels = Pixmap::new(edge, edge)?;
    let scale = edge as f32 / tree.size().width();
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    Some(pixels)
}

/// The picture Atlas came with, brought down to `edge`.
fn original(edge: u32) -> Option<Pixmap> {
    let png = include_bytes!("../assets/icons/atlas-app-icon.png");
    let mut art = image::load_from_memory(png).ok()?.into_rgba8();
    // Faded first: mixed with their neighbours, clear pixels would darken the outline.
    for px in art.pixels_mut() {
        let [r, g, b, a] = px.0;
        let faded = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
        px.0 = [faded(r), faded(g), faded(b), a];
    }
    let mut art = image::imageops::resize(&art, edge, edge, FilterType::CatmullRom);
    for px in art.pixels_mut() {
        let [r, g, b, a] = px.0;
        px.0 = [r.min(a), g.min(a), b.min(a), a];
    }
    Pixmap::from_vec(art.into_raw(), IntSize::from_wh(edge, edge)?)
}

type Drawing = (&'static str, Option<u32>, u32);

thread_local! {
    /// What the windows show, and what they showed last.
    static DRAWINGS: RefCell<LruCache<Drawing, Arc<RenderImage>>> =
        RefCell::new(LruCache::new(NonZeroUsize::MIN.saturating_add(63)));
}

/// The icon as large as `size` at zoom 1, drawn for exactly the pixels it covers. It is drawn
/// once and kept: painting it again costs nothing.
pub(crate) fn picture(
    id: &str,
    color: Option<Hsla>,
    size: f32,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Div {
    let edge = f32::from(rem_px_abs(size, window)) * window.scale_factor();
    let color = color.filter(|_| takes_color(id)).map(kit::hex);
    let key = (find(id).id, color, edge.round().max(1.0) as u32);
    let mut dropped = None;
    let art = DRAWINGS.with_borrow_mut(|drawings| {
        if let Some(art) = drawings.get(&key) {
            return Some(art.clone());
        }
        let art = draw(key.0, key.1, key.2).and_then(texture_of)?;
        dropped = drawings.push(key, art.clone());
        Some(art)
    });
    if let Some((_, art)) = dropped {
        cx.drop_image(art, Some(window));
    }
    div()
        .flex_none()
        .size(rem_px(size))
        .children(art.map(|art| gpui::img(art).size_full()))
}

/// The chosen icon, wherever the interface shows its logo.
pub(crate) fn logo(settings: &Settings, size: f32, window: &mut Window, cx: &mut gpui::App) -> Div {
    let color = color(settings, cx.theme().accent);
    picture(&settings.app_icon, color, size, window, cx)
}

/// The icon as an `.ico` file; empty if it could not be drawn.
pub(crate) fn ico(id: &str, color: Option<u32>) -> Vec<u8> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    let frame = |edge: u32| {
        let pixels = draw(id, color, edge)?;
        let straight = pixels.pixels().iter().flat_map(|px| {
            let px = px.demultiply();
            [px.red(), px.green(), px.blue(), px.alpha()]
        });
        let straight: Vec<u8> = straight.collect();
        IcoFrame::as_png(&straight, edge, edge, image::ExtendedColorType::Rgba8).ok()
    };
    let frames: Vec<_> = SIZES.into_iter().filter_map(frame).collect();
    let mut file = Vec::new();
    match IcoEncoder::new(&mut file).encode_images(&frames) {
        Ok(()) => file,
        Err(_) => Vec::new(),
    }
}

fn folder() -> PathBuf {
    atlas_core::util::config::config_dir().join("icons")
}

/// The file of the chosen icon. Each look has a name of its own: Windows remembers icons by
/// their path. `None` stands for the original one, which is inside `atlas.exe`.
fn file_name(settings: &Settings, accent: u32) -> Option<String> {
    let icon = find(&settings.app_icon);
    icon.art?;
    let color = color(settings, kit::rgb(accent)).filter(|_| takes_color(icon.id));
    Some(match color.map(kit::hex) {
        Some(color) => format!("atlas-{}-{color:06x}.ico", icon.id),
        None => format!("atlas-{}.ico", icon.id),
    })
}

/// Writes the chosen icon in the configuration, clears the earlier ones away and returns where
/// it is; `None` for the original one. Reaches the disk: not on the main thread.
#[allow(clippy::disallowed_methods)] // reason: runs on a worker thread, as said above
pub(crate) fn save(settings: &Settings, accent: u32) -> Option<PathBuf> {
    let folder = folder();
    let name = file_name(settings, accent);
    if let Some(name) = name.as_ref().filter(|name| !folder.join(name).is_file()) {
        let color = color(settings, kit::rgb(accent)).map(kit::hex);
        let draft = folder.join("draft");
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&draft, ico(&settings.app_icon, color)))
            .and_then(|()| std::fs::rename(&draft, folder.join(name)));
        if let Err(error) = written {
            tracing::warn!(%error, "app icon not saved");
            return None;
        }
    }
    for file in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        if name
            .as_ref()
            .is_none_or(|name| file.file_name() != name.as_str())
        {
            let _ = std::fs::remove_file(file.path());
        }
    }
    name.map(|name| folder.join(name))
}

/// What the whole process wears, whichever of its windows asked for it.
#[cfg(windows)]
#[derive(Default)]
struct Worn {
    /// Name of its file.
    file: Option<String>,
    change: Option<gpui::Task<()>>,
}

#[cfg(windows)]
impl gpui::Global for Worn {}

/// The icon worn the last time, whose file is the only one left.
#[allow(clippy::disallowed_methods)] // reason: one small folder, before anything is shown
pub(crate) fn last_worn() -> Option<PathBuf> {
    let mut files = std::fs::read_dir(folder()).ok()?.flatten();
    let file = files.find(|file| file.path().extension().is_some_and(|kind| kind == "ico"))?;
    Some(file.path())
}

/// Before the first window: the last icon again. Returned for the tray, which comes later.
#[cfg(windows)]
pub(crate) fn put_on(cx: &mut gpui::App) -> Option<PathBuf> {
    let file = last_worn()?;
    let name = file.file_name().and_then(|name| name.to_str());
    cx.default_global::<Worn>().file = name.map(str::to_owned);
    cx.set_app_icon(Some(&file));
    Some(file)
}

/// Wear the chosen icon everywhere: the windows, then the tray and the shortcuts. To be
/// called whenever the choice or the accent may have changed; does nothing when neither did.
#[cfg(windows)]
pub(crate) fn wear(settings: &Settings, cx: &mut gpui::App) {
    let accent = kit::hex(cx.theme().accent);
    let name = file_name(settings, accent);
    let worn = cx.default_global::<Worn>();
    if worn.file == name {
        return;
    }
    worn.file = name;
    let settings = settings.clone();
    let change = cx.spawn(async move |cx| {
        // A colour being mixed changes at every move.
        let settled = std::time::Duration::from_millis(250);
        cx.background_executor().timer(settled).await;
        let file = cx.background_spawn(async move { save(&settings, accent) });
        let file = file.await;
        cx.update(|cx| cx.set_app_icon(file.as_deref()));
        // To the end, even if another icon is chosen meanwhile: that one waits for its turn.
        let apply = async move {
            static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _turn = TURN.lock();
            atlas_win_space::app_icon::apply(file.as_deref());
        };
        cx.background_spawn(apply).detach();
    });
    cx.default_global::<Worn>().change = Some(change);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_drawn_at_every_size_windows_asks_for() {
        for icon in &ICONS {
            for color in [None, Some(0xffffff), Some(0x000000)] {
                let file = ico(icon.id, color);
                assert_eq!(file[..6], [0, 0, 1, 0, SIZES.len() as u8, 0], "{}", icon.id);
                for (entry, edge) in file[6..].chunks(16).zip(SIZES) {
                    let word =
                        |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap());
                    let (length, start) = (word(8) as usize, word(12) as usize);
                    let frame = image::load_from_memory(&file[start..start + length]).unwrap();
                    assert_eq!((frame.width(), frame.height()), (edge, edge), "{}", icon.id);
                    let drawn = frame.to_rgba8().pixels().filter(|px| px.0[3] > 200).count();
                    assert!(
                        drawn as u32 > edge * edge / 3,
                        "{} {edge}: {drawn}",
                        icon.id
                    );
                }
            }
        }
        let colored: Vec<_> = ICONS.iter().filter(|icon| takes_color(icon.id)).collect();
        assert_eq!(colored.len(), 6, "neither the original nor the map");
        assert_eq!(find("from-a-later-version").id, "atlas");
    }

    #[test]
    fn each_look_has_a_file_of_its_own() {
        let name = |icon: &str, color: Option<&str>| {
            let settings = Settings {
                app_icon: icon.into(),
                app_icon_color: color.map(Into::into),
                ..Settings::default()
            };
            file_name(&settings, 0x0a84ff)
        };
        assert_eq!(name("atlas", Some("accent")), None);
        assert_eq!(name("from-a-later-version", None), None);
        assert_eq!(
            name("map", Some("#ff0000")).as_deref(),
            Some("atlas-map.ico")
        );
        assert_eq!(name("tabs", None).as_deref(), Some("atlas-tabs.ico"));
        let accent = Some("atlas-tabs-0a84ff.ico");
        assert_eq!(name("tabs", Some("accent")).as_deref(), accent);
        assert_eq!(name("tabs", Some("#0A84FF")).as_deref(), accent);
    }

    #[test]
    fn the_shades_of_a_folder_part_whatever_its_colour() {
        for color in [0xffffff, 0x000000, 0x0a84ff, 0xffcc00, 0x8e8e93] {
            let light = shades(color).map(|shade| Hsla::parse_hex(&shade).unwrap().lightness);
            let [back, shadow, top, bottom, edge] = light;
            assert!(shadow < back && back < bottom && bottom < top && top < edge);
            assert!(shadow > 0.1 && edge < 0.96, "{light:?}");
        }
    }
}
