use gpui::{canvas, point, px, AnyElement, ColorExt as _, Hsla, IntoElement, PathBuilder, Styled};
use std::{sync::OnceLock, time::Instant};

const SPOKES: u16 = 8;
const TURNS_PER_SECOND: f64 = 1.25;

/// How strongly a spoke shows. Each lights up in turn, then fades until the next one.
fn strength(seconds: f64, spoke: u16) -> f32 {
    let place = f64::from(spoke) / f64::from(SPOKES);
    let since_lit = (seconds * TURNS_PER_SECOND - place).rem_euclid(1.0) as f32;
    0.18 + 0.72 * (1.0 - since_lit).powi(2)
}

/// Wheel of spokes that light up clockwise. A monotonic clock says where it is, so every
/// wheel turns in step and a stall never makes it jump back.
pub(crate) fn loading_spinner(color: Hsla, animate: bool) -> AnyElement {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _cx| {
            let seconds = if animate {
                epoch.elapsed().as_secs_f64()
            } else {
                0.0
            };
            let side = bounds.size.width.min(bounds.size.height);
            let (inner, outer, half) = (side * 0.21, side * 0.42, side * 0.052);
            for spoke in 0..SPOKES {
                let turn = f32::from(spoke) / f32::from(SPOKES) - 0.25;
                let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
                // `along` runs from the centre outwards, `across` to its side.
                let at = |along, across| {
                    bounds.center() + point(along * cos - across * sin, along * sin + across * cos)
                };
                let cap = point(half, half);
                let mut bar = PathBuilder::fill();
                bar.move_to(at(inner, -half));
                bar.line_to(at(outer, -half));
                bar.arc_to(cap, px(0.0), false, true, at(outer, half));
                bar.line_to(at(inner, half));
                bar.arc_to(cap, px(0.0), false, true, at(inner, -half));
                bar.close();
                if let Ok(path) = bar.build() {
                    window.paint_path(path, color.opacity(strength(seconds, spoke)));
                }
            }
            if animate {
                window.request_animation_frame();
            }
        },
    )
    .size(super::rem_px(18.0))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spokes_light_up_in_turn_and_wrap_after_stalls() {
        let turn = 1.0 / TURNS_PER_SECOND;
        let step = turn / f64::from(SPOKES);
        assert!((strength(0.0, 0) - 0.9).abs() < 0.001);
        // The next spoke is the dimmest one just before its turn, then the brightest.
        assert!(strength(step * 0.99, 1) < 0.2);
        assert!((strength(step, 1) - 0.9).abs() < 0.001);
        assert!(strength(step, 0) < strength(step, 1));
        assert!((strength(turn * 1000.25, 5) - strength(turn * 0.25, 5)).abs() < 0.001);
    }
}
