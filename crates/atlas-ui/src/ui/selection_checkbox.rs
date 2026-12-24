//! Checkbox of file cards, table rows and the table header, painted on the canvas.

use crate::ui::motion::Spring;
use gpui::ColorExt as _;
use gpui::{hsla, px, size, Bounds, Pixels, Point, Window};
use gpui_component::ActiveTheme;
use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// Checkbox size (logical px) in row views.
pub const ROW_SIZE: f32 = 15.0;
/// The mark lands with a small bounce.
const POP: Spring = Spring {
    omega: 34.0,
    zeta: 0.56,
};

/// Visible checkbox transitions, keyed by file identity instead of recycled indices.
/// Ordinary repaints and hover never restart the selection pop.
pub(crate) struct SelectionFeedback<K> {
    visible: HashMap<K, Option<Instant>>,
}

impl<K: Eq + Hash + Clone> Default for SelectionFeedback<K> {
    fn default() -> Self {
        Self {
            visible: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Clone> SelectionFeedback<K> {
    /// Since when each of these is selected. One that comes into view selected always was.
    pub(crate) fn sample(&mut self, items: &[(K, bool)], now: Instant) -> Vec<Option<Instant>> {
        let long_ago = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
        let mut next = HashMap::with_capacity(items.len());
        let timestamps = items
            .iter()
            .map(|(key, shown)| {
                let at = shown.then(|| match self.visible.get(key) {
                    Some(since) => since.unwrap_or(now),
                    None => long_ago,
                });
                next.insert(key.clone(), at);
                at
            })
            .collect();
        self.visible = next;
        timestamps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkbox_feedback_follows_identity_without_restarting_on_repaint_or_sort() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        let mut feedback = SelectionFeedback::default();
        assert_eq!(
            feedback.sample(&[("a", false), ("b", false)], now),
            [None, None]
        );
        assert_eq!(
            feedback.sample(&[("a", true), ("b", true)], later),
            [Some(later), Some(later)]
        );
        assert_eq!(
            feedback.sample(&[("b", true), ("a", true)], later + Duration::from_secs(1)),
            [Some(later), Some(later)]
        );
        feedback.sample(&[("a", false), ("b", true)], later);
        assert_eq!(
            feedback.sample(&[("a", true), ("b", true)], now),
            [Some(now), Some(later)]
        );
    }

    #[test]
    fn checkbox_feedback_prunes_files_that_leave_the_viewport() {
        let now = Instant::now();
        let mut feedback = SelectionFeedback::default();
        feedback.sample(&[("a", true), ("b", true)], now);
        feedback.sample(&[("b", true)], now);
        assert_eq!(feedback.visible.len(), 1);
        assert!(!feedback.visible.contains_key("a"));
        let back = feedback.sample(&[("a", true)], now);
        assert!(
            back[0].is_some_and(|since| since < now),
            "the mark pops again"
        );
        feedback.sample(&[], now);
        assert!(feedback.visible.is_empty());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckState {
    Empty,
    Mixed,
    Checked,
}

/// Paints a checkbox around `center`, inverted when it lies on the accent colour. Its
/// mark pops in just after `checked_at`; `None` for one that was there all along.
pub(crate) fn paint(
    window: &mut Window,
    cx: &mut gpui::App,
    center: Point<Pixels>,
    size_px: f32,
    state: CheckState,
    on_accent: bool,
    checked_at: Option<Instant>,
) {
    let theme = cx.theme();
    let (mut accent, mut mark) = (theme.accent, theme.accent_foreground);
    if on_accent {
        std::mem::swap(&mut accent, &mut mark);
    }
    let (fill, border) = if theme.mode.is_dark() {
        (gpui::black().opacity(0.30), gpui::white().opacity(0.36))
    } else {
        (gpui::white().opacity(0.92), hsla(0.64, 0.10, 0.20, 0.28))
    };
    let elapsed = checked_at
        .map(|at| at.elapsed().as_secs_f32())
        .filter(|t| !cx.reduce_motion() && *t < POP.settle_secs(0.02));
    if elapsed.is_some() {
        window.request_animation_frame();
    }
    let pop = elapsed.map_or(1.0, |t| POP.value(t).max(0.0));
    let square = |edge: f32| Bounds::centered_at(center, size(px(edge), px(edge)));

    if state == CheckState::Empty || pop < 1.0 {
        window.paint_quad(gpui::quad(
            square(size_px),
            px(size_px * 0.30),
            fill,
            px(1.0),
            border,
            Default::default(),
        ));
    }
    if state == CheckState::Empty {
        return;
    }
    let edge = size_px * (0.5 + 0.5 * pop);
    window.paint_quad(
        gpui::fill(square(edge), accent.opacity(pop.min(1.0))).corner_radii(px(edge * 0.30)),
    );
    let glyph = if state == CheckState::Mixed {
        crate::ui::icons::AtlasIcon::Minus.path()
    } else {
        "icons/check.svg"
    };
    crate::ui::surface::paint_svg_icon(window, cx, square(edge * 0.78), glyph, mark);
}
