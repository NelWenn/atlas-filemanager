//! Durations and springs shared by several parts of the window. The springs of the sheets,
//! menus and panels are in `kit`.

use gpui::Animation;
use std::time::Duration;

// Tabs need enough time for their layout slot to collapse while neighbouring
// tabs visibly settle into the released space. Shorter values read as a snap.
pub const TAB_MS: u64 = 150;
pub const PANE_MS: u64 = 90;
// Layout motion has its own budget: entrances explain the new split, while
// exits release space sooner. Neither curve overshoots the pane's neighbours.
pub const SPLIT_OPEN_MS: u64 = 240;
pub const SPLIT_CLOSE_MS: u64 = 140;

/// Whether the person asked the system for no animations.
pub(crate) fn system_still() -> bool {
    #[cfg(windows)]
    {
        use windows::UI::ViewManagement::UISettings;
        let animated = UISettings::new().and_then(|system| system.AnimationsEnabled());
        animated.is_ok_and(|on| !on)
    }
    #[cfg(not(windows))]
    false
}

pub fn ease_out_quart(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

/// Motion presets expressed as frequency and damping; GPUI CE owns the solver.
#[derive(Clone, Copy)]
pub struct Spring {
    /// Natural angular frequency (rad/s). Higher = snappier.
    pub omega: f32,
    /// Damping ratio: <1 overshoots, 1 critical (no overshoot), >1 sluggish.
    pub zeta: f32,
}

impl Spring {
    pub const fn config(self) -> gpui::SpringConfig {
        gpui::spring(self.omega * self.omega, 2.0 * self.zeta * self.omega, 1.0)
    }

    pub fn value(self, t: f32) -> f32 {
        self.config()
            .step(gpui::SpringState::default(), 1.0, t.max(0.0))
            .position
    }

    pub fn settle_secs(self, eps: f32) -> f32 {
        self.config()
            .settle_time(gpui::SpringState::default(), 1.0, eps)
            .as_secs_f32()
    }

    pub fn settle(self) -> Duration {
        Duration::from_secs_f32(self.settle_secs(0.02))
    }
}

/// Table neighbours settle without bouncing into adjacent hit targets.
pub const TABLE_SPRING: Spring = Spring {
    omega: 32.0,
    zeta: 1.0,
};

/// Rows carry more visual mass than column dividers; they settle more gently.
pub const ROW_REORDER_SPRING: Spring = Spring {
    omega: 32.0,
    zeta: 1.0,
};
pub const ROW_REORDER_FADE_MS: f32 = 120.0;

pub fn animation(ms: u64) -> Animation {
    Animation::new(gpui::Motion::new(Duration::from_millis(ms)).with_easing(ease_out_quart))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Styled as _;

    #[test]
    fn hover_motion_uses_transparency_without_replacing_authored_materials() {
        let mut bare = gpui::div().motion_feedback();
        assert_eq!(
            bare.style().background,
            Some(gpui::transparent_black().into())
        );
        let mut filled = gpui::div().bg(gpui::white()).motion_feedback();
        assert_eq!(filled.style().background, Some(gpui::white().into()));
    }

    #[test]
    fn spring_step_response() {
        let s = Spring {
            omega: 26.0,
            zeta: 0.62,
        };
        assert_eq!(s.value(0.0), 0.0, "starts at rest position 0");
        // Underdamped → overshoots past 1.0 somewhere before settling.
        let peak = (0..200)
            .map(|i| s.value(i as f32 * 0.001))
            .fold(0.0_f32, f32::max);
        assert!(peak > 1.0, "underdamped spring overshoots, got {peak}");
        // Settled within eps of 1.0 by its own settle time.
        let v = s.value(s.settle_secs(0.02));
        assert!((v - 1.0).abs() < 0.05, "settles to ~1.0, got {v}");
    }
}

pub trait MotionFeedbackExt: gpui::InteractiveElement + gpui::Styled + Sized {
    #[track_caller]
    fn motion_feedback(mut self) -> Self {
        // An absent background is transparent. GPUI's default Fill is opaque
        // black, so author the transparent endpoint before asking it to animate.
        if self.style().background.is_none() {
            self.style().background = Some(gpui::transparent_black().into());
        }
        // Likewise an absent opacity means opaque, but would animate from zero.
        self.style().opacity.get_or_insert(1.0);
        self.transitions(|t| {
            t.bg(gpui::millis(120))
                .text_color(gpui::millis(120))
                .opacity(gpui::millis(120))
        })
    }
}

impl<T: gpui::InteractiveElement + gpui::Styled + Sized> MotionFeedbackExt for T {}
