//! Direct sidebar ink. Native wrappers own gestures, focus, tooltips and menus;
//! one clipped leaf shapes and paints each row instead of an icon/text subtree.
use crate::ui::{
    icons::AtlasIcon,
    surface::{line_width, paint_rounded, paint_theme_icon_duotone, shape_text_truncated, Slot},
};
use gpui::ColorExt as _;
use gpui::{canvas, point, prelude::*, px, Corners, Hsla, IntoElement, RenderImage, TextAlign};
use std::sync::Arc;

pub(crate) const ICON: f32 = 17.0;
pub(crate) const ICON_GAP: f32 = 9.0;
const TRAILING_GAP: f32 = 8.0;
const TRAILING_TEXT: f32 = 12.0;
const DOT: f32 = 6.0;
const METER: (f32, f32) = (34.0, 4.0);

pub(crate) enum RowIcon {
    Theme(AtlasIcon, Hsla),
    Texture(Arc<RenderImage>),
    Swatch(Hsla),
    None,
}

/// What a row says at its right end.
pub(crate) enum Trailing {
    Text(String, Hsla),
    Dot(Hsla),
    /// Filled fraction of a small capsule.
    Meter(f32, Hsla),
}

pub(crate) struct RowInk {
    label: String,
    leading: RowIcon,
    trailing: Option<Trailing>,
    color: Hsla,
    windows: bool,
}

impl RowInk {
    pub fn new(label: impl Into<String>, leading: RowIcon, color: Hsla, windows: bool) -> Self {
        Self {
            label: label.into(),
            leading,
            trailing: None,
            color,
            windows,
        }
    }

    pub fn trailing(mut self, trailing: impl Into<Option<Trailing>>) -> Self {
        self.trailing = trailing.into();
        self
    }

    pub fn into_element(self) -> impl IntoElement {
        let Self {
            label,
            leading,
            trailing,
            color,
            windows,
        } = self;
        let has_leading = !matches!(leading, RowIcon::None);
        canvas(
            move |bounds, window, _cx| {
                crate::perf::count("sidebar_ink.prepaint");
                let _span = crate::perf::span("sidebar_ink.prepaint");
                let visible = bounds.intersect(&window.content_mask().bounds);
                if visible.size.width <= px(0.0) || visible.size.height <= px(0.0) {
                    return None;
                }
                let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
                let style = window.text_style();
                let font = style.font();
                let size = style.font_size.to_pixels(window.rem_size());
                let width = f32::from(bounds.size.width);
                let prefix = if has_leading {
                    (ICON + ICON_GAP) * zoom
                } else {
                    0.0
                };
                let detail = match &trailing {
                    Some(Trailing::Text(text, color)) => Some(shape_text_truncated(
                        text,
                        &font,
                        px(TRAILING_TEXT * zoom),
                        *color,
                        width * 0.48,
                        window,
                    )),
                    _ => None,
                };
                let trailing_width = match &trailing {
                    Some(Trailing::Dot(_)) => (DOT + TRAILING_GAP) * zoom,
                    Some(Trailing::Meter(..)) => (METER.0 + TRAILING_GAP) * zoom,
                    _ => detail
                        .as_ref()
                        .map_or(0.0, |line| line_width(line) + TRAILING_GAP * zoom),
                };
                let label = shape_text_truncated(
                    &label,
                    &font,
                    size,
                    color,
                    (width - prefix - trailing_width).max(0.0),
                    window,
                );
                Some((label, detail, trailing, prefix, zoom, f32::from(size)))
            },
            move |bounds, ink, window, cx| {
                let Some((label, detail, trailing, prefix, zoom, size)) = ink else {
                    return;
                };
                crate::perf::count("sidebar_ink.paint");
                let _span = crate::perf::span("sidebar_ink.paint");
                let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let centred = |x: f32, w: f32, h: f32| {
                    Slot::new(x, (height - h) * 0.5, w, h).to_bounds(bounds.origin)
                };
                window.paint_layer(bounds, |window| {
                    let icon = ICON * zoom;
                    match &leading {
                        RowIcon::Theme(glyph, color) => paint_theme_icon_duotone(
                            window,
                            cx,
                            bounds.origin,
                            Slot::new(0.0, (height - icon) * 0.5, icon, icon),
                            *glyph,
                            windows,
                            icon,
                            *color,
                        ),
                        RowIcon::Texture(texture) => {
                            let at = crate::ui::thumbs::contain_bounds(
                                texture,
                                centred(0.0, icon, icon),
                            );
                            let _ = window.paint_image(
                                at,
                                at,
                                Corners::all(px(0.0)),
                                texture.clone(),
                                0,
                                false,
                            );
                        }
                        RowIcon::Swatch(color) => {
                            let dot = 10.0 * zoom;
                            paint_rounded(
                                window,
                                centred((icon - dot) * 0.5, dot, dot),
                                dot * 0.5,
                                *color,
                            );
                        }
                        RowIcon::None => {}
                    }
                    let line = |at: f32, size: f32| {
                        let tall = size * 1.25;
                        (
                            point(
                                bounds.left() + px(at),
                                bounds.top() + px((height - tall) * 0.5),
                            ),
                            px(tall),
                        )
                    };
                    let (at, tall) = line(prefix, size);
                    let _ = label.paint(at, tall, TextAlign::Left, None, window, cx);
                    match trailing {
                        Some(Trailing::Dot(color)) => {
                            let dot = DOT * zoom;
                            paint_rounded(window, centred(width - dot, dot, dot), dot * 0.5, color);
                        }
                        Some(Trailing::Meter(filled, color)) => {
                            let (w, h) = (METER.0 * zoom, METER.1 * zoom);
                            paint_rounded(
                                window,
                                centred(width - w, w, h),
                                h * 0.5,
                                color.opacity(0.22),
                            );
                            // Never thinner than its own round ends.
                            let filled = (w * filled.clamp(0.0, 1.0)).max(h);
                            paint_rounded(window, centred(width - w, filled, h), h * 0.5, color);
                        }
                        _ => {}
                    }
                    if let Some(detail) = detail {
                        let (at, tall) = line(
                            (width - line_width(&detail)).max(prefix),
                            TRAILING_TEXT * zoom,
                        );
                        let _ = detail.paint(at, tall, TextAlign::Left, None, window, cx);
                    }
                });
            },
        )
        .flex_1()
        .min_w(px(0.0))
        .h_full()
    }
}

pub(crate) fn icon_or_texture(
    icon: AtlasIcon,
    texture: Option<Arc<RenderImage>>,
    color: Hsla,
) -> RowIcon {
    texture.map_or(RowIcon::Theme(icon, color), RowIcon::Texture)
}
