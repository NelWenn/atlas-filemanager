//! The raised pill behind the sidebar's current row. It is a view of its own under the
//! sidebar's: it glides from row to row without a single row being laid out again.

use crate::ui::dg::motion::RetainedSpring;
use crate::ui::{kit, rem_px_abs};
use atlas_model::location::Location;
use gpui::{fill, prelude::*, px, Bounds, ContentMask, Context, Corners, Pixels, SharedString};
use gpui::{App, Edges, Window};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

/// How far the pill's shadow spreads past its row.
const HALO: f32 = 8.0;

#[derive(Clone)]
struct Row {
    id: SharedString,
    bounds: Bounds<Pixels>,
    /// What its section and the scroller leave visible around it.
    mask: Bounds<Pixels>,
}

#[derive(Default)]
struct Spot {
    /// The row that was clicked last, and the place it led to.
    picked: Option<(SharedString, Option<Location>)>,
    claimed: bool,
    row: Option<Row>,
    region: ContentMask<Pixels>,
}

/// Where the current row stands: written while the sidebar draws, read by the pill.
#[derive(Clone, Default)]
pub(crate) struct PillCell(Rc<RefCell<Spot>>);

impl PillCell {
    /// Starts a new drawing of the rows, `here` being the folder on screen.
    pub fn restart(&self, here: Option<&Location>) {
        let spot = &mut *self.0.borrow_mut();
        spot.row = None;
        let claimed = std::mem::take(&mut spot.claimed);
        spot.picked = spot
            .picked
            .take()
            .filter(|(_, place)| claimed && (place.is_none() || place.as_ref() == here))
            .map(|(id, _)| (id, here.cloned()));
    }

    pub fn pick(&self, id: SharedString) {
        let spot = &mut *self.0.borrow_mut();
        spot.picked = Some((id, None));
        spot.claimed = true;
    }

    /// Several rows may lead to the folder on screen, yet one alone is raised: the row that
    /// was clicked, else the first one that stands for it by itself.
    pub fn claim(&self, id: &SharedString, by_order: bool) -> bool {
        let spot = &mut *self.0.borrow_mut();
        let wins = !spot.claimed
            && match &spot.picked {
                Some((picked, _)) => picked == id,
                None => by_order,
            };
        spot.claimed |= wins;
        wins
    }

    pub fn record_row(
        &self,
        id: SharedString,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let spot = self.0.clone();
        move |bounds, window, _| {
            spot.borrow_mut().row = Some(Row {
                id: id.clone(),
                bounds,
                mask: window.content_mask().bounds,
            });
        }
    }

    pub fn record_region(&self) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let spot = self.0.clone();
        move |_, window, _| spot.borrow_mut().region = window.content_mask()
    }
}

pub(crate) struct SelectionPill {
    spot: PillCell,
    row: Option<Row>,
    /// How far behind its row it still is. Scrolling moves both, so it never lags there.
    lag: RetainedSpring,
    shown: RetainedSpring,
}

impl SelectionPill {
    pub fn new(spot: PillCell) -> Self {
        let now = Instant::now();
        Self {
            spot,
            row: None,
            lag: RetainedSpring::new(0.0, now),
            shown: RetainedSpring::new(0.0, now),
        }
    }

    fn paint(&mut self, window: &mut Window, cx: &mut App) {
        let now = Instant::now();
        let still = cx.reduce_motion();
        let glide = kit::GLIDE.config();
        let (target, region) = {
            let spot = self.spot.0.borrow();
            (spot.row.clone(), spot.region)
        };
        let goal = if target.is_some() { 1.0 } else { 0.0 };
        let (mut lag, mut sliding) = self.lag.sample_with_precision(0.0, still, now, glide, 0.1);
        if let Some(target) = target {
            match &self.row {
                Some(row) if row.id != target.id && !still => {
                    let by = f32::from(row.bounds.top() - target.bounds.top());
                    self.lag.shift(by);
                    lag += by;
                    sliding = true;
                }
                Some(_) => {}
                // Nothing was raised: it appears in place.
                None => {
                    self.lag = RetainedSpring::new(0.0, now);
                    (lag, sliding) = (0.0, false);
                }
            }
            self.row = Some(target);
        }
        let (shown, fading) = self
            .shown
            .sample_with_precision(goal, still, now, glide, 0.001);
        if sliding || fading {
            window.request_animation_frame();
        }
        let Some(row) = &self.row else {
            return;
        };
        if goal == 0.0 && !fading {
            self.row = None;
            return;
        }

        let mut bounds = row.bounds;
        bounds.origin.y += px(lag);
        // A folding section hides the pill with its row, and its halo a little before.
        let seen = row.bounds.intersect(&row.mask).size.height / row.bounds.size.height;
        let clip = if sliding {
            region.bounds
        } else {
            row.mask
                .extend(Edges::vertical(px(HALO * seen.clamp(0.0, 1.0))))
        };
        let clip = ContentMask {
            bounds: clip,
            ..Default::default()
        };
        let ink = kit::ink(cx);
        let corners = Corners::all(rem_px_abs(crate::ui::sidebar_rows::ROW_RADIUS, window));
        window.with_content_mask(Some(region), |window| {
            window.with_content_mask(Some(clip), |window| {
                window.with_element_opacity(Some(shown.clamp(0.0, 1.0)), |window| {
                    window.paint_drop_shadows_with_corner_smoothing(
                        bounds,
                        corners,
                        0.6,
                        &kit::pill_shadow(ink.dark),
                    );
                    window.paint_quad_with_corner_smoothing(
                        fill(bounds, ink.raised).corner_radii(corners),
                        0.6,
                    );
                });
            });
        });
    }
}

impl Render for SelectionPill {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| view.update(cx, |this, cx| this.paint(window, cx)),
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_of_the_rows_leading_to_a_folder_is_raised() {
        let cell = PillCell::default();
        let rows: [SharedString; 3] = ["place".into(), "bookmark".into(), "recent".into()];
        let folder = Location::Directory("/a".into());
        let raised = |here: &Location| {
            cell.restart(Some(here));
            // Recent rows never stand for a folder by themselves.
            rows.iter()
                .filter(|id| cell.claim(id, id.as_ref() != "recent"))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(raised(&folder), ["place"]);
        // The clicked row wins for as long as its folder stays on screen.
        cell.pick(rows[2].clone());
        assert_eq!(raised(&folder), ["recent"]);
        assert_eq!(raised(&folder), ["recent"]);
        assert_eq!(raised(&Location::RecycleBin), ["place"]);
        assert_eq!(raised(&folder), ["place"]);
        // A clicked row that is gone gives way at the next drawing.
        cell.pick("removed".into());
        assert!(raised(&folder).is_empty());
        assert_eq!(raised(&folder), ["place"]);
    }
}
