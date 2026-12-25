use sf_protocol::{DisplayInfo, Rect};

#[derive(Debug, Clone, Copy)]
pub(crate) struct DisplayTransform {
    origin: [f64; 2],
    px_per_pt: [f64; 2],
    pt_per_px: [f64; 2],
}

impl DisplayTransform {
    pub(crate) fn new(display: &DisplayInfo, frame_size: [u32; 2]) -> Option<Self> {
        let points = [f64::from(display.width_pt), f64::from(display.height_pt)];
        let frame = frame_size.map(f64::from);
        if !points
            .into_iter()
            .chain(frame)
            .all(|v| v.is_finite() && v > 0.0)
        {
            return None;
        }
        Some(Self {
            origin: [display.origin_x.into(), display.origin_y.into()],
            px_per_pt: [frame[0] / points[0], frame[1] / points[1]],
            pt_per_px: [points[0] / frame[0], points[1] / frame[1]],
        })
    }

    pub(crate) fn frame_edges(&self, bounds: Rect, pad_pt: f64) -> [f64; 4] {
        let x = f64::from(bounds.x) - self.origin[0];
        let y = f64::from(bounds.y) - self.origin[1];
        [
            (x - pad_pt) * self.px_per_pt[0],
            (y - pad_pt) * self.px_per_pt[1],
            (x + f64::from(bounds.w) + pad_pt) * self.px_per_pt[0],
            (y + f64::from(bounds.h) + pad_pt) * self.px_per_pt[1],
        ]
    }

    pub(crate) fn display_rect(&self, [x0, y0, x1, y1]: [f64; 4]) -> Rect {
        let x = |px: f64| round_i32(self.origin[0] + px * self.pt_per_px[0]);
        let y = |px: f64| round_i32(self.origin[1] + px * self.pt_per_px[1]);
        let (left, top) = (x(x0), y(y0));
        Rect::new(
            left,
            top,
            (x(x1) - left).max(0) as u32,
            (y(y1) - top).max(0) as u32,
        )
    }
}

fn round_i32(v: f64) -> i32 {
    v.round()
        .clamp(i32::MIN as f64 / 2.0, i32::MAX as f64 / 2.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_or_non_positive_metrics_are_refused() {
        let good = DisplayInfo::default();
        assert!(DisplayTransform::new(&good, [1280, 800]).is_some());
        for frame in [[0, 800], [1280, 0]] {
            assert!(DisplayTransform::new(&good, frame).is_none());
        }
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            for display in [
                DisplayInfo {
                    width_pt: bad,
                    ..good.clone()
                },
                DisplayInfo {
                    height_pt: bad,
                    ..good.clone()
                },
            ] {
                assert!(DisplayTransform::new(&display, [1280, 800]).is_none());
            }
        }
    }
}
