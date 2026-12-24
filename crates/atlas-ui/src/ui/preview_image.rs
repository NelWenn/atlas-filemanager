//! Zooming and moving the picture in Quick Look.

use gpui::{point, px, size, Bounds, Pixels, Point};

/// How a picture sits in its frame. The zoom multiplies the size that fits, `pan` is the
/// distance between both centres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    pub zoom: f32,
    pub pan: (f32, f32),
}

impl Placement {
    pub(crate) const FIT: Self = Self {
        zoom: 1.0,
        pan: (0.0, 0.0),
    };
}

/// The area a picture is shown in, in window coordinates.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub bounds: Bounds<Pixels>,
    /// Size of the whole picture once it fits.
    pub fit: (f32, f32),
    /// Zoom that shows it at its actual size.
    pub actual: f32,
}

impl Frame {
    /// The picture always covers the frame, or stays centred where it is smaller.
    fn clamp(&self, placement: Placement) -> Placement {
        let zoom = placement.zoom.clamp(1.0, (self.actual * 4.0).max(8.0));
        let side = |pan: f32, fit: f32, frame: Pixels| {
            let room = ((fit * zoom - f32::from(frame)) * 0.5).max(0.0);
            pan.clamp(-room, room)
        };
        let (frame, (x, y)) = (self.bounds.size, placement.pan);
        Placement {
            zoom,
            pan: (
                side(x, self.fit.0, frame.width),
                side(y, self.fit.1, frame.height),
            ),
        }
    }

    /// The point of the picture under the pointer stays there.
    pub(crate) fn zoomed(&self, from: Placement, factor: f32, pointer: Point<Pixels>) -> Placement {
        let zoom = self.clamp(Placement {
            zoom: from.zoom * factor,
            ..from
        });
        let ratio = zoom.zoom / from.zoom;
        let at = pointer - self.bounds.center();
        let slide = |pan: f32, at: Pixels| (pan - f32::from(at)) * ratio + f32::from(at);
        self.clamp(Placement {
            zoom: zoom.zoom,
            pan: (slide(from.pan.0, at.x), slide(from.pan.1, at.y)),
        })
    }

    pub(crate) fn moved(&self, from: Placement, by: Point<Pixels>) -> Placement {
        let (x, y) = from.pan;
        self.clamp(Placement {
            pan: (x + f32::from(by.x), y + f32::from(by.y)),
            ..from
        })
    }

    /// A double click goes from the whole picture to its actual size and back. A picture
    /// that is whole at its actual size doubles instead.
    pub(crate) fn toggled(&self, from: Placement, pointer: Point<Pixels>) -> Placement {
        if from.zoom > 1.0 {
            return Placement::FIT;
        }
        let zoom = if self.actual > 1.05 { self.actual } else { 2.0 };
        self.zoomed(from, zoom, pointer)
    }

    pub(crate) fn picture(&self, placement: Placement) -> Bounds<Pixels> {
        let Placement { zoom, pan } = placement;
        Bounds::centered_at(
            self.bounds.center() + point(px(pan.0), px(pan.1)),
            size(px(self.fit.0 * zoom), px(self.fit.1 * zoom)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            bounds: Bounds::new(point(px(100.0), px(50.0)), size(px(600.0), px(400.0))),
            fit: (600.0, 400.0),
            actual: 3.0,
        }
    }

    #[test]
    fn wheel_zoom_keeps_the_image_point_under_the_pointer() {
        let frame = frame();
        let pointer = point(px(250.0), px(330.0));
        let under = |placement: Placement| {
            let picture = frame.picture(placement);
            (
                (pointer.x - picture.left()) / picture.size.width,
                (pointer.y - picture.top()) / picture.size.height,
            )
        };
        let near = |a: (f32, f32), b: (f32, f32)| {
            assert!(
                (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
                "{a:?} {b:?}"
            );
        };
        let once = frame.zoomed(Placement::FIT, 1.4, pointer);
        near(under(once), under(Placement::FIT));
        near(under(frame.zoomed(once, 2.0, pointer)), under(once));
    }

    #[test]
    fn a_picture_never_leaves_its_frame() {
        let frame = frame();
        let close = frame.toggled(Placement::FIT, frame.bounds.center());
        assert_eq!(close.zoom, 3.0);
        let thrown = frame.moved(close, point(px(9000.0), px(-9000.0)));
        assert_eq!(thrown.pan, (600.0, -400.0));
        assert_eq!(frame.toggled(thrown, frame.bounds.center()), Placement::FIT);
        assert_eq!(
            frame.zoomed(close, 0.01, frame.bounds.origin),
            Placement::FIT
        );
    }
}
