//! Flat UI surfaces: math layout + measured text + hit slots + theme icons.
//!
//! Custom GPUI Elements use this kit so chrome is ~1 layout node while still
//! matching div-chrome look (Fluent vs Phosphor, xs/sm type scale).

use crate::ui::icons::{windows_icon_glyph, AtlasIcon};
use gpui::AppContext as _;
use gpui::{
    point, px, size, transparent_black, Bounds, Corners, Edges, Font, FontFeatures, FontStyle,
    FontWeight, Hsla, Pixels, ShapedLine, SharedString, TextAlign, TextRun, Window,
};

/// Axis-aligned rect in surface-local pixels (origin = surface top-left).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Slot {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Slot {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, lx: f32, ly: f32) -> bool {
        lx >= self.x && lx < self.x + self.w && ly >= self.y && ly < self.y + self.h
    }

    pub fn to_bounds(&self, origin: gpui::Point<Pixels>) -> Bounds<Pixels> {
        Bounds {
            origin: point(origin.x + px(self.x), origin.y + px(self.y)),
            size: size(px(self.w.max(0.0)), px(self.h.max(0.0))),
        }
    }
}

// ── Chrome type scale (matches old .text_xs / .text_sm / .text_base) ─────────

/// Nothing redraws a canvas when the pointer goes from one of its logical controls to
/// another. Repaint only when the logical target changes.
/// Capture also clears a stale hover when an overlay consumes the bubble event.
pub(crate) fn track_hover<K: Clone + PartialEq + 'static>(
    key: SharedString,
    hitboxes: std::sync::Arc<Vec<gpui::Hitbox>>,
    origin: gpui::Point<Pixels>,
    hits: std::sync::Arc<Vec<(Slot, K)>>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Option<K> {
    let position = window.mouse_position();
    let over = move |window: &Window| hitboxes.iter().any(|hitbox| hitbox.is_hovered(window));
    let current = hover_target(&hits, origin, position, over(window));
    let state = window.use_keyed_state(key, cx, |_, _| None::<K>);
    state.update(cx, |last, _| *last = current.clone());
    let owner = window.current_view();
    window.on_mouse_event::<gpui::MouseMoveEvent>(move |event, phase, window, cx| {
        if phase != gpui::DispatchPhase::Capture {
            return;
        }
        let next = hover_target(&hits, origin, event.position, over(window));
        let changed = state.update(cx, |last, _| {
            if *last == next {
                false
            } else {
                *last = next;
                true
            }
        });
        if changed {
            crate::perf::count("dg.hover.target_changed");
            cx.notify(owner);
        }
    });
    current
}

fn hover_target<K: Clone>(
    hits: &[(Slot, K)],
    origin: gpui::Point<Pixels>,
    position: gpui::Point<Pixels>,
    visible: bool,
) -> Option<K> {
    visible
        .then(|| {
            hit_first(
                hits,
                f32::from(position.x - origin.x),
                f32::from(position.y - origin.y),
            )
        })
        .flatten()
}

/// UI font at a specific size (keeps family/weight from window style).
pub(crate) fn chrome_ui_font(window: &Window) -> Font {
    window.text_style().font()
}

fn fluent_icons_font() -> Font {
    use std::sync::LazyLock;
    static FONT: LazyLock<Font> = LazyLock::new(|| Font {
        family: SharedString::from("Segoe Fluent Icons"),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::default(),
        style: FontStyle::default(),
    });
    FONT.clone()
}

// ── Text ────────────────────────────────────────────────────────────────────

/// Shape a single-line label (measured width via [`line_width`]).
pub(crate) fn shape_text(
    text: impl Into<SharedString>,
    font: &Font,
    font_size: Pixels,
    color: Hsla,
    window: &Window,
) -> ShapedLine {
    let text_ss: SharedString = text.into();
    let run = TextRun {
        len: text_ss.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
        letter_spacing: None,
    };
    window
        .text_system()
        .shape_line(text_ss, font_size, &[run], None)
}

/// Shapes a single line of text with binary-search UTF-8 truncation ('…') if it exceeds `max_text_w`.
///
/// Implements the Digital Grove / Pexer algorithm:
/// 1. Measures full string; returns immediately if it fits (0-allocation fast path).
/// 2. Measures ellipsis glyph '…'.
/// 3. Binary searches UTF-8 char boundary indices for the maximal fit.
pub(crate) fn shape_text_truncated(
    text: &str,
    font: &Font,
    font_size: Pixels,
    color: Hsla,
    max_text_w: f32,
    window: &Window,
) -> ShapedLine {
    let full = shape_text(text, font, font_size, color, window);
    if text.is_empty() || max_text_w <= 0.0 || line_width(&full) <= max_text_w {
        return full;
    }

    let ellipsis = "…";
    let el_line = shape_text(ellipsis, font, font_size, color, window);
    let el_w = line_width(&el_line);
    if el_w >= max_text_w {
        return el_line;
    }

    let target_w = max_text_w - el_w;
    let char_indices: Vec<usize> = text.char_indices().map(|(idx, _)| idx).collect();
    let mut low = 0;
    let mut high = char_indices.len();
    let mut best_byte = 0;

    while low <= high && high > 0 {
        let mid = low + (high - low) / 2;
        let byte_idx = if mid < char_indices.len() {
            char_indices[mid]
        } else {
            text.len()
        };
        let sub = &text[..byte_idx];
        let sub_line = shape_text(sub, font, font_size, color, window);
        if line_width(&sub_line) <= target_w {
            best_byte = byte_idx;
            low = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            high = mid - 1;
        }
    }

    let mut elided = text[..best_byte].to_string();
    elided.push('…');
    shape_text(&elided, font, font_size, color, window)
}

/// Shapes a file name, cut in its middle when too long like in Finder: the end of a
/// name, extension included, tells files apart as well as its start does.
pub(crate) fn shape_name(
    name: &str,
    font: &Font,
    font_size: Pixels,
    color: Hsla,
    max_w: f32,
    window: &Window,
) -> ShapedLine {
    let full = shape_text(name.to_string(), font, font_size, color, window);
    let full_w = line_width(&full);
    if name.is_empty() || full_w <= max_w {
        return full;
    }
    let chars: Vec<char> = name.chars().collect();
    let cut = |kept: usize| shape_text(cut_middle(&chars, kept), font, font_size, color, window);
    // The proportional guess lands within a letter or two of the answer.
    let mut kept = (chars.len() as f32 * (max_w / full_w).max(0.0)) as usize;
    let mut line = cut(kept);
    while kept > 0 && line_width(&line) > max_w {
        kept -= 1;
        line = cut(kept);
    }
    while kept + 1 < chars.len() {
        let longer = cut(kept + 1);
        if line_width(&longer) > max_w {
            break;
        }
        kept += 1;
        line = longer;
    }
    line
}

/// `kept` letters of a name, half from each end, around an ellipsis.
fn cut_middle(chars: &[char], kept: usize) -> String {
    let kept = kept.min(chars.len());
    let tail = kept / 2;
    let head: String = chars[..kept - tail].iter().collect();
    let tail: String = chars[chars.len() - tail..].iter().collect();
    // A dot beside the ellipsis would read as a fourth one.
    let edge = [' ', '.'];
    let (head, tail) = (head.trim_end_matches(edge), tail.trim_start_matches(edge));
    format!("{head}…{tail}")
}

/// A file name on one line, or two when it is long: broken where a reader would, then
/// cut in its middle if it still does not fit.
pub(crate) fn wrap_name(
    name: &str,
    font: &Font,
    font_size: Pixels,
    color: Hsla,
    max_w: f32,
    window: &Window,
) -> Vec<ShapedLine> {
    let full = shape_text(name.to_string(), font, font_size, color, window);
    let Some(fits) = full.index_for_x(px(max_w)) else {
        return vec![full];
    };
    let fits_below = |rest: &str| {
        let rest = shape_text(rest.to_string(), font, font_size, color, window);
        line_width(&rest) <= max_w
    };
    let (first, rest) = name.split_at(break_name(name, fits, fits_below));
    if first.is_empty() {
        return vec![shape_name(name, font, font_size, color, max_w, window)];
    }
    vec![
        shape_text(first.trim_end().to_string(), font, font_size, color, window),
        shape_name(rest.trim_start(), font, font_size, color, max_w, window),
    ]
}

/// Where a name whose first `fits` bytes fill a line should break: after its last space,
/// dash or underscore, unless that leaves the line half empty and the rest too long.
fn break_name(name: &str, fits: usize, fits_below: impl Fn(&str) -> bool) -> usize {
    let fits = (0..=fits.min(name.len()))
        .rev()
        .find(|at| name.is_char_boundary(*at))
        .unwrap_or(0);
    name[..fits]
        .rfind([' ', '-', '_'])
        .map(|at| at + 1)
        .filter(|at| *at * 2 > fits || fits_below(&name[*at..]))
        .unwrap_or(fits)
}

#[inline]
pub(crate) fn line_width(line: &ShapedLine) -> f32 {
    f32::from(line.width())
}

/// Top of the paint box for shaped text inside a slot.
///
/// Pass this as `origin.y` to `ShapedLine::paint` and pass **`slot_h` as
/// `line_height`**. GPUI centers glyphs inside that box — do **not** also
/// subtract font_size/2 (that double-shifts labels up/down).
pub(crate) fn text_origin_y(slot_y: f32, zoom: f32) -> f32 {
    // Tiny optical nudge like Details rows (`ROW_TEXT_Y_NUDGE`).
    slot_y - 1.0 * zoom
}

// ── Hit testing ──────────────────────────────────────────────────────────────

/// First hit among slots (earlier entries win — put close/resize before body).
pub(crate) fn hit_first<T: Clone>(slots: &[(Slot, T)], lx: f32, ly: f32) -> Option<T> {
    for (slot, id) in slots {
        if slot.contains(lx, ly) {
            return Some(id.clone());
        }
    }
    None
}

// ── Paint primitives ─────────────────────────────────────────────────────────

pub(crate) fn paint_rounded(window: &mut Window, bounds: Bounds<Pixels>, radius: f32, color: Hsla) {
    paint_rounded_corners(window, bounds, Corners::all(px(radius.max(0.0))), color);
}

pub(crate) fn paint_rounded_corners(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    corners: Corners<Pixels>,
    color: Hsla,
) {
    let quad = gpui::quad(
        bounds,
        corners,
        color,
        Edges::all(px(0.0)),
        transparent_black(),
        Default::default(),
    );
    // Same continuous corners as `rounded_smoothing_ios`; a full pill stays a pill.
    let pill = corners.top_left * 2.0 >= bounds.size.width.min(bounds.size.height);
    window.paint_quad_with_corner_smoothing(quad, if pill { 0.0 } else { 0.6 });
}

pub(crate) fn paint_svg_icon(
    window: &mut Window,
    cx: &mut gpui::App,
    bounds: Bounds<Pixels>,
    path: &'static str,
    color: Hsla,
) {
    let _ = window.paint_svg(
        bounds,
        SharedString::from(path),
        None,
        Default::default(),
        color,
        cx,
    );
}

/// An icon turned around its centre, in turns.
pub(crate) fn paint_svg_turned(
    window: &mut Window,
    cx: &mut gpui::App,
    bounds: Bounds<Pixels>,
    path: &'static str,
    color: Hsla,
    turns: f32,
) {
    let scale = window.scale_factor();
    let center = bounds.center();
    let matrix = gpui::TransformationMatrix::unit()
        .translate(center.scale(scale))
        .rotate(gpui::radians(turns * std::f32::consts::TAU))
        .translate(center.scale(-scale));
    let _ = window.paint_svg(bounds, SharedString::from(path), None, matrix, color, cx);
}

/// The same font with digits of one width, for columns of numbers.
pub(crate) fn tabular(font: &Font) -> Font {
    let mut font = font.clone();
    font.features = FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
    font
}

/// Same policy as `theme_icon`: Fluent glyph on Windows themes, Phosphor SVG otherwise.
pub(crate) fn paint_theme_icon(
    window: &mut Window,
    cx: &mut gpui::App,
    origin: gpui::Point<Pixels>,
    slot: Slot,
    kind: AtlasIcon,
    windows_theme: bool,
    // Icon pixel size already zoom-scaled (e.g. 15.0 * zoom).
    icon_px: f32,
    color: Hsla,
) {
    if slot.w < 8.0 || slot.h < 8.0 {
        return;
    }
    let sz = icon_px.max(1.0);
    let b = Bounds {
        origin: point(
            origin.x + px(slot.x + (slot.w - sz) * 0.5),
            origin.y + px(slot.y + (slot.h - sz) * 0.5),
        ),
        size: size(px(sz), px(sz)),
    };

    // Prefer the bundled duotone SVG; Fluent glyphs are outline-only.
    let has_duotone = kind.duotone_path() != kind.path();
    let use_fluent = windows_theme && kind.has_windows_glyph() && !has_duotone;
    if use_fluent {
        let glyph = windows_icon_glyph(kind);
        let font = fluent_icons_font();
        let line = shape_text(glyph, &font, px(sz), color, window);
        let w = line_width(&line);
        let x = f32::from(b.origin.x) + (sz - w) * 0.5;
        let _ = line.paint(
            point(px(x), b.origin.y),
            px(sz),
            TextAlign::Left,
            None,
            window,
            cx,
        );
    } else {
        paint_svg_icon(window, cx, b, kind.path(), color);
    }
}

/// Same policy as [`paint_theme_icon`], but renders the Phosphor Duotone SVG
/// variant (tinted 20% fill + crisp outline) on non-Fluent themes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_theme_icon_duotone(
    window: &mut Window,
    cx: &mut gpui::App,
    origin: gpui::Point<Pixels>,
    slot: Slot,
    kind: AtlasIcon,
    windows_theme: bool,
    icon_px: f32,
    color: Hsla,
) {
    if slot.w < 8.0 || slot.h < 8.0 {
        return;
    }
    let sz = icon_px.max(1.0);
    let b = Bounds {
        origin: point(
            origin.x + px(slot.x + (slot.w - sz) * 0.5),
            origin.y + px(slot.y + (slot.h - sz) * 0.5),
        ),
        size: size(px(sz), px(sz)),
    };

    // Prefer the bundled duotone SVG; Fluent glyphs are outline-only.
    let has_duotone = kind.duotone_path() != kind.path();
    let use_fluent = windows_theme && kind.has_windows_glyph() && !has_duotone;
    if use_fluent {
        let glyph = windows_icon_glyph(kind);
        let font = fluent_icons_font();
        let line = shape_text(glyph, &font, px(sz), color, window);
        let w = line_width(&line);
        let x = f32::from(b.origin.x) + (sz - w) * 0.5;
        let _ = line.paint(
            point(px(x), b.origin.y),
            px(sz),
            TextAlign::Left,
            None,
            window,
            cx,
        );
    } else {
        paint_svg_icon(window, cx, b, kind.duotone_path(), color);
    }
}

#[cfg(test)]
mod hover_tests {
    use super::*;

    #[test]
    fn names_break_after_a_word_or_where_the_line_ends() {
        let below = |rest: &str| rest.len() <= 18;
        assert_eq!(break_name("Présentation produit.pptx", 20, below), 14);
        assert_eq!(break_name("budget_2026_final.xlsx", 14, below), 12);
        // An early space is kept as long as the rest still fits on the second line.
        assert_eq!(break_name("Démo de l’application.mp4", 22, |_| true), 9);
        assert_eq!(break_name("Le Déroulement complet.mp4", 14, below), 14);
        // An accent is never cut in two.
        assert_eq!(break_name("éàü", 3, below), 2);
    }

    #[test]
    fn long_names_lose_their_middle_and_keep_their_extension() {
        let name: Vec<char> = "Contrat de prestation.docx".chars().collect();
        assert_eq!(cut_middle(&name, 14), "Contrat…on.docx");
        assert_eq!(cut_middle(&name, 10), "Contr…docx");
        assert_eq!(cut_middle(&name, 0), "…");
        assert_eq!(cut_middle(&['é', 'à'], 9), "é…à");
    }

    #[test]
    fn chrome_targets_follow_offsets_priorities_disabled_gaps_and_occlusion() {
        // A moved/split pane at 200% zoom: specific chevrons must win over the
        // address background, and disabled navigation must not open the finder.
        let hits = vec![
            (Slot::new(0.0, 0.0, 52.0, 52.0), "back"),
            (Slot::new(140.0, 0.0, 28.0, 52.0), "chevron"),
            (Slot::new(104.0, 0.0, 100.0, 52.0), "segment"),
            (Slot::new(104.0, 0.0, 200.0, 52.0), "finder"),
        ];
        let origin = point(px(400.0), px(120.0));
        let at =
            |x: f32, visible| hover_target(&hits, origin, point(px(400.0 + x), px(130.0)), visible);
        assert_eq!(at(20.0, true), Some("back"));
        assert_eq!(at(70.0, true), None);
        assert_eq!(at(120.0, true), Some("segment"));
        assert_eq!(at(150.0, true), Some("chevron"));
        assert_eq!(at(240.0, true), Some("finder"));
        assert_eq!(at(304.0, true), None);
        assert_eq!(at(150.0, false), None);
    }
}
