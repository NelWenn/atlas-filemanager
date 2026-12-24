//! Time-based wheel easing. Pixel input and programmatic scrolling bypass it.

use std::time::Instant;

/// Fractions of a notch arrive at the pace of their device, not of the display: half of
/// what remains is travelled every 8 ms, enough to even them out without being felt.
const FINE_EASE: f32 = 0.75;

#[derive(Default, Debug)]
pub(super) struct WheelScroll {
    target: Option<[f32; 2]>,
    sampled_at: Option<Instant>,
    fine: bool,
    band: RubberBand,
}

/// Content pulled past its end by a touchpad, as on a Mac. Windows does not say when the
/// fingers leave it: each step counts for less as the pull lasts, so that the inertia that
/// follows them cannot hold the content there.
#[derive(Default, Debug)]
struct RubberBand {
    pull: [f32; 2],
    give: f32,
    stepped_at: Option<Instant>,
    sampled_at: Option<Instant>,
}

impl RubberBand {
    /// What the content never moves by, in pixels, however hard it is pulled.
    const LENGTH: f32 = 96.0;

    fn push(&mut self, past: [f32; 2], now: Instant) {
        let pause = self
            .stepped_at
            .replace(now)
            .map_or(f32::MAX, |last| now.saturating_duration_since(last).as_secs_f32());
        self.give = if past == [0.0; 2] || pause > 0.15 {
            1.0
        } else {
            self.give * (-pause / 0.12).exp()
        };
        for axis in 0..2 {
            self.pull[axis] += past[axis] * self.give;
        }
    }

    fn sample(&mut self, now: Instant) {
        let elapsed = self
            .sampled_at
            .replace(now)
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.pull = self.pull.map(|pull| pull * (-12.5 * elapsed).exp());
        if self.pull.iter().all(|pull| pull.abs() < 0.9) {
            self.pull = [0.0; 2];
            self.sampled_at = None;
        }
    }
}

impl WheelScroll {
    pub(super) fn cancel(&mut self) {
        self.target = None;
        self.sampled_at = None;
        self.fine = false;
    }

    pub(super) fn is_active(&self) -> bool {
        self.target.is_some() || self.band.pull != [0.0; 2]
    }

    /// How far from its place the content shows while it is pulled past its end.
    pub(super) fn stretch(&self) -> [f32; 2] {
        self.band
            .pull
            .map(|pull| pull * 0.55 / (1.0 + pull.abs() * 0.55 / RubberBand::LENGTH))
    }

    /// Take a wheel step, `boost`ed when it is a whole notch. `false` when `delta` is made
    /// of pixels, which already follow the finger.
    pub(super) fn push_wheel(
        &mut self,
        delta: crate::ScrollDelta,
        offset: [f32; 2],
        pixels: [f32; 2],
        boost: f32,
        max: [f32; 2],
        now: Instant,
    ) -> bool {
        self.fine = matches!(delta, crate::ScrollDelta::PreciseLines(_));
        if matches!(delta, crate::ScrollDelta::Pixels(_)) {
            return false;
        }
        let boost = if self.fine { 1.0 } else { boost.max(1.0) };
        self.push(offset, pixels.map(|step| step * boost), max, now);
        true
    }

    pub(super) fn push(&mut self, offset: [f32; 2], delta: [f32; 2], max: [f32; 2], now: Instant) {
        let mut target = self.target.unwrap_or(offset);
        let mut past = [0.0; 2];
        for axis in 0..2 {
            // Reverse from the visible position, without first finishing the old glide.
            let remaining = target[axis] - offset[axis];
            if delta[axis] * remaining < 0.0 {
                target[axis] = offset[axis];
            }
            let wanted = target[axis] + delta[axis];
            target[axis] = wanted.clamp(-max[axis].max(0.0), 0.0);
            if max[axis] > 0.0 {
                past[axis] = wanted - target[axis];
            }
        }
        if self.fine {
            self.band.push(past, now);
        }
        self.target = Some(target);
        self.sampled_at.get_or_insert(now);
    }

    pub(super) fn sample(
        &mut self,
        offset: [f32; 2],
        max: [f32; 2],
        ease: f32,
        now: Instant,
    ) -> Option<[f32; 2]> {
        self.band.sample(now);
        let mut target = self.target?;
        for axis in 0..2 {
            target[axis] = target[axis].clamp(-max[axis].max(0.0), 0.0);
        }
        self.target = Some(target);
        let elapsed = now
            .saturating_duration_since(self.sampled_at.unwrap_or(now))
            .as_secs_f32();
        self.sampled_at = Some(now);
        let ease = if self.fine && ease > 0.0 { ease.max(FINE_EASE) } else { ease };
        // A suspended/occluded window resumes from its visible position. Time
        // spent asleep is not an animation frame and must not consume the glide.
        let elapsed = if elapsed > 0.25 || elapsed == 0.0 { 0.0 } else { elapsed.max(0.001) };
        // `ease` retains its public meaning at 60 Hz. The exponential's time
        // constant makes extra layout passes and faster displays travel identically.
        let alpha = if ease <= 0.0 || ease >= 1.0 {
            1.0
        } else {
            let lambda = -(1.0 - ease).log2() * 60.0;
            1.0 - (-lambda * elapsed).exp2()
        };
        if (0..2).all(|axis| (target[axis] - offset[axis]).abs() < 0.5) {
            self.cancel();
            return Some(target);
        }
        let next = std::array::from_fn(|axis| offset[axis] + (target[axis] - offset[axis]) * alpha);
        if alpha >= 1.0 {
            self.cancel();
        }
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn equal_elapsed_time_gives_equal_travel_at_any_refresh_rate() {
        let now = Instant::now();
        let mut results = Vec::new();
        for hz in [60, 120, 144, 240] {
            let mut scroll = WheelScroll::default();
            let mut offset = [0.0; 2];
            scroll.push(offset, [0.0, -240.0], [1000.0; 2], now);
            for frame in 1..=hz / 6 {
                offset = scroll
                    .sample(
                        offset,
                        [1000.0; 2],
                        0.32,
                        now + Duration::from_secs_f64(f64::from(frame) / f64::from(hz)),
                    )
                    .unwrap();
            }
            results.push(offset[1]);
        }
        assert!(results.iter().all(|y| (*y - results[0]).abs() < 0.001));
    }

    #[test]
    fn fractions_of_a_notch_catch_up_faster_and_pixels_are_refused() {
        use crate::{ScrollDelta, point, px};
        let now = Instant::now();
        let travelled = |delta| {
            let mut scroll = WheelScroll::default();
            assert!(scroll.push_wheel(delta, [0.0; 2], [0.0, -60.0], 1.5, [1000.0; 2], now));
            let frame = now + Duration::from_micros(8333);
            (scroll.target.unwrap()[1], scroll.sample([0.0; 2], [1000.0; 2], 0.32, frame).unwrap()[1])
        };
        let (target, fine) = travelled(ScrollDelta::PreciseLines(point(0.0, -2.5)));
        assert_eq!(target, -60.0);
        assert!((fine + 30.0).abs() < 0.1);
        let (target, notch) = travelled(ScrollDelta::Lines(point(0.0, -3.0)));
        assert_eq!(target, -90.0);
        assert!(notch > fine);
        let pixels = ScrollDelta::Pixels(point(px(0.0), px(-60.0)));
        assert!(!WheelScroll::default().push_wheel(pixels, [0.0; 2], [0.0, -60.0], 1.5, [1000.0; 2], now));
    }

    #[test]
    fn a_touchpad_pulls_the_content_past_its_end_and_its_inertia_lets_go() {
        use crate::{ScrollDelta, point};
        let (offset, max) = ([0.0, -500.0], [0.0, 500.0]);
        let mut now = Instant::now();
        let mut scroll = WheelScroll::default();
        let mut furthest = 0.0_f32;
        for frame in 0..240 {
            let seconds = frame as f32 / 120.0;
            let step = [-3.0, -25.0 * (-seconds / 0.325).exp()];
            now += Duration::from_micros(8333);
            scroll.push_wheel(ScrollDelta::PreciseLines(point(0.0, -1.0)), offset, step, 1.0, max, now);
            scroll.sample(offset, max, 0.3, now);
            let [x, y] = scroll.stretch();
            assert_eq!(x, 0.0, "nothing to scroll that way");
            assert!(seconds < 0.7 || y > -1.0, "still {y} after {seconds} s");
            furthest = furthest.min(y);
        }
        assert!((-50.0..-20.0).contains(&furthest), "{furthest}");
        assert!(!scroll.is_active());

        scroll.push_wheel(ScrollDelta::Lines(point(0.0, -3.0)), offset, [0.0, -60.0], 1.0, max, now);
        assert_eq!(scroll.stretch(), [0.0; 2], "a mouse wheel stops dead");
    }

    #[test]
    fn reversing_one_axis_keeps_the_other_axis_target() {
        let now = Instant::now();
        let mut scroll = WheelScroll::default();
        scroll.push([-100.0; 2], [-120.0; 2], [1000.0; 2], now);
        scroll.push([-110.0; 2], [30.0, 0.0], [1000.0; 2], now);
        assert_eq!(scroll.target, Some([-80.0, -220.0]));
    }

    #[test]
    fn boundary_input_does_not_build_up_a_hidden_backlog() {
        let now = Instant::now();
        let mut scroll = WheelScroll::default();
        for _ in 0..20 {
            scroll.push([0.0, -100.0], [0.0, -120.0], [100.0; 2], now);
        }
        scroll.push([0.0, -100.0], [0.0, 30.0], [100.0; 2], now);
        assert_eq!(scroll.target, Some([0.0, -70.0]));
    }

    #[test]
    fn content_shrink_clamps_and_settles_without_more_frames() {
        let now = Instant::now();
        let mut scroll = WheelScroll::default();
        scroll.push([0.0; 2], [0.0, -100.0], [1000.0; 2], now);
        assert_eq!(scroll.sample([0.0; 2], [0.0; 2], 0.32, now), Some([0.0; 2]));
        assert!(!scroll.is_active());
    }

    #[test]
    fn repeated_layout_at_the_same_time_does_not_advance_scroll() {
        let now = Instant::now();
        let mut scroll = WheelScroll::default();
        scroll.push([0.0; 2], [0.0, -100.0], [1000.0; 2], now);
        let time = now + Duration::from_millis(16);
        let next = scroll.sample([0.0; 2], [1000.0; 2], 0.32, time).unwrap();
        assert_eq!(scroll.sample(next, [1000.0; 2], 0.32, time), Some(next));
    }

    #[test]
    fn cancellation_and_instant_motion_do_not_replay_the_target() {
        let now = Instant::now();
        let mut scroll = WheelScroll::default();
        scroll.push([0.0; 2], [0.0, -100.0], [1000.0; 2], now);
        scroll.cancel();
        assert_eq!(scroll.sample([0.0; 2], [1000.0; 2], 0.32, now), None);
        scroll.push([0.0; 2], [0.0, -100.0], [1000.0; 2], now);
        assert_eq!(
            scroll.sample([0.0; 2], [1000.0; 2], 0.0, now),
            Some([0.0, -100.0])
        );
        assert!(!scroll.is_active());
    }

    #[test]
    fn resuming_after_idle_has_zero_delta_then_continues() {
        let now = Instant::now();
        let mut scroll = WheelScroll::default();
        scroll.push([0.0; 2], [0.0, -240.0], [1000.0; 2], now);
        let resumed = now + Duration::from_secs(10);
        assert_eq!(
            scroll.sample([0.0; 2], [1000.0; 2], 0.32, resumed),
            Some([0.0; 2])
        );
        let next = scroll
            .sample(
                [0.0; 2],
                [1000.0; 2],
                0.32,
                resumed + Duration::from_millis(16),
            )
            .unwrap();
        assert!(next[1] < 0.0 && next[1] > -240.0);
    }

    #[test]
    fn positive_submillisecond_ticks_use_the_minimum_timestep() {
        let now = Instant::now();
        let sample = |dt| {
            let mut scroll = WheelScroll::default();
            scroll.push([0.0; 2], [0.0, -240.0], [1000.0; 2], now);
            scroll.sample([0.0; 2], [1000.0; 2], 0.32, now + dt).unwrap()
        };
        assert_eq!(sample(Duration::from_micros(100)), sample(Duration::from_millis(1)));
        assert_eq!(sample(Duration::ZERO), [0.0; 2]);
    }
}
