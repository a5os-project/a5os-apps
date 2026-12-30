use crate::document::Rect;

#[derive(Clone, Copy, Default)]
pub struct View {
    pub zoom: Option<f64>,
    pub pan: (f64, f64),
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    center: (f64, f64),
    width: i32,
    height: i32,
}

impl View {
    pub fn next_page(&self, height: i32, viewport: i32) -> Self {
        // Keep the reading scale but start at the top of the new page.
        let top = (height as f64 * self.zoom.unwrap_or(0.) - viewport as f64) / 2.;
        Self {
            zoom: self.zoom,
            pan: (0., top.max(0.)),
        }
    }

    pub fn layout(&self, window: (i32, i32), image: (i32, i32)) -> Layout {
        let (w, h) = (window.0 as f64, window.1 as f64);
        let (iw, ih) = (image.0 as f64, image.1 as f64);
        let scale = self
            .zoom
            .unwrap_or_else(|| ((w - 40.).max(1.) / iw).min((h - 40.).max(1.) / ih).min(1.));
        let position = |space: f64, size: f64, pan: f64| {
            let margin = (space - size * scale) / 2.;
            margin + pan.clamp(margin.min(0.), (-margin).max(0.))
        };
        Layout {
            x: position(w, iw, self.pan.0),
            y: position(h, ih, self.pan.1),
            scale,
            center: (w / 2., h / 2.),
            width: image.0,
            height: image.1,
        }
    }
}

impl Layout {
    pub fn can_pan(&self) -> bool {
        self.width as f64 * self.scale > self.center.0 * 2.
            || self.height as f64 * self.scale > self.center.1 * 2.
    }

    // Use the visible (clamped) offset, even after dragging past an edge.
    pub fn pan(&self) -> (f64, f64) {
        (
            self.x + self.width as f64 * self.scale / 2. - self.center.0,
            self.y + self.height as f64 * self.scale / 2. - self.center.1,
        )
    }

    pub fn zoom_by(&self, factor: f64, anchor: Option<(f64, f64)>) -> View {
        let scale = (self.scale * factor).clamp(0.01, 16.);
        let ratio = scale / self.scale;
        let (x, y) = anchor.unwrap_or(self.center);
        let (px, py) = self.pan();
        View {
            zoom: Some(scale),
            pan: (
                px * ratio + (x - self.center.0) * (1. - ratio),
                py * ratio + (y - self.center.1) * (1. - ratio),
            ),
        }
    }

    pub fn selection(&self, start: (f64, f64), end: (f64, f64)) -> Option<Rect> {
        let range = |a: f64, b: f64, offset: f64, max: i32| {
            let pixel = |v: f64| ((v - offset) / self.scale).round().clamp(0., max as f64) as i32;
            let (a, b) = (pixel(a), pixel(b));
            (a.min(b), (a - b).abs())
        };
        let (x, width) = range(start.0, end.0, self.x, self.width);
        let (y, height) = range(start.1, end.1, self.y, self.height);
        (width > 0 && height > 0).then_some(Rect {
            x,
            y,
            width,
            height,
        })
    }

    // Work in document pixels, even at fractional zoom. Start in the middle
    // of the visible area and follow the moving edge past the viewport.
    pub fn adjust_area(
        &self,
        area: Option<Rect>,
        dx: i32,
        dy: i32,
        resize: bool,
    ) -> (Rect, (f64, f64)) {
        let axis =
            |bounds: Option<(i32, i32)>, delta: i32, total: i32, offset: f64, center: f64| {
                let (mut start, mut size) = bounds.unwrap_or_else(|| {
                    let visible = ((2. * center / self.scale) as i32).clamp(1, total);
                    let size = (visible / 2).max(1);
                    let middle = ((center - offset) / self.scale).round() as i32;
                    ((middle - size / 2).clamp(0, total - size), size)
                });
                if resize {
                    size = (size + delta).clamp(1, total - start);
                } else {
                    start = (start + delta).clamp(0, total - size);
                }
                let edge = if resize || delta > 0 {
                    start + size
                } else {
                    start
                };
                let pixel = offset + edge as f64 * self.scale;
                let shift = if delta == 0 {
                    0.
                } else {
                    pixel.clamp(0., center * 2.) - pixel
                };
                (start, size, shift)
            };
        let (x, width, sx) = axis(
            area.map(|r| (r.x, r.width)),
            dx,
            self.width,
            self.x,
            self.center.0,
        );
        let (y, height, sy) = axis(
            area.map(|r| (r.y, r.height)),
            dy,
            self.height,
            self.y,
            self.center.1,
        );
        let (px, py) = self.pan();
        (
            Rect {
                x,
                y,
                width,
                height,
            },
            (px + sx, py + sy),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_area_stays_inside_image_and_follows_zoom() {
        let layout = View::default().layout((540, 540), (1000, 500));
        let (r, _) = layout.adjust_area(None, 1, 0, false);
        assert_eq!(
            r,
            Rect {
                x: 251,
                y: 125,
                width: 500,
                height: 250
            }
        );
        let (r, _) = layout.adjust_area(Some(r), -500, 900, false);
        assert_eq!((r.x, r.y), (0, 250));
        let (r, _) = layout.adjust_area(Some(r), -500, 900, true);
        assert_eq!((r.width, r.height), (1, 250));
        let layout = View {
            zoom: Some(2.),
            ..View::default()
        }
        .layout((200, 200), (400, 400));
        let (r, pan) = layout.adjust_area(None, 60, 0, false);
        assert_eq!((r.x, r.width, pan), (235, 50, (-70., 0.)));
        let tiny = View::default().layout((360, 480), (1, 1));
        let (r, _) = tiny.adjust_area(None, -1, 10, true);
        assert_eq!(
            r,
            Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1
            }
        );
    }

    #[test]
    fn fit_and_reverse_drag_clip_to_image() {
        let layout = View::default().layout((540, 540), (1000, 500));
        assert_eq!((layout.x, layout.y, layout.scale), (20., 145., 0.5));
        assert_eq!(
            layout.selection((560., 245.), (0., 0.)),
            Some(Rect {
                x: 0,
                y: 0,
                width: 1000,
                height: 200
            })
        );
        assert_eq!(layout.selection((0., 0.), (100., 100.)), None);
    }

    #[test]
    fn page_turns_keep_zoom_and_start_at_the_top() {
        let view = View {
            zoom: Some(0.5),
            pan: (-100., -50.),
        };
        let next = view.next_page(1600, 400).layout((500, 400), (1200, 1600));
        assert_eq!((next.x, next.y, next.scale), (-50., 0., 0.5));
        assert!(next.can_pan());
        let fit = View::default()
            .next_page(1600, 400)
            .layout((500, 400), (1200, 1600));
        assert_eq!(fit.y, 20.);
        assert!(!fit.can_pan());
    }

    #[test]
    fn wheel_zoom_preserves_the_pixel_under_the_pointer() {
        let view = View {
            zoom: Some(1.),
            pan: (-5000., 60.),
        };
        let before = view.layout((500, 300), (800, 600));
        let cursor = (370., 120.);
        let after = before
            .zoom_by(1.25, Some(cursor))
            .layout((500, 300), (800, 600));
        assert_eq!((cursor.0 - after.x) / after.scale, cursor.0 - before.x);
        assert_eq!((cursor.1 - after.y) / after.scale, cursor.1 - before.y);
        assert_eq!(before.zoom_by(100., None).zoom, Some(16.));
        assert_eq!(before.zoom_by(0.001, None).zoom, Some(0.01));
    }

    #[test]
    fn pan_stops_at_both_edges() {
        let view = View {
            zoom: Some(2.),
            pan: (-5000., 1000.),
        };
        let layout = view.layout((500, 300), (400, 200));
        assert_eq!((layout.x, layout.y), (-300., 0.));
    }
}
