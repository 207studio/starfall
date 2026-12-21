use sf_protocol::Rect;

const COLS: usize = 256;
const ROWS: usize = 160;
const MAX_RECTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra,
    Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DirtyRegion {
    pub rects: Vec<Rect>,
    pub bounding: Rect,
    pub changed_ratio: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Pixels<'a> {
    pub(crate) bytes: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub(crate) stride: usize,
    red: usize,
    blue: usize,
}

impl<'a> Pixels<'a> {
    pub fn new(
        bytes: &'a [u8],
        width: u32,
        height: u32,
        stride: usize,
        format: PixelFormat,
    ) -> Option<Self> {
        let row = (width as usize).checked_mul(4)?;
        let last = (height.checked_sub(1)? as usize).checked_mul(stride)?;
        if width == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || stride < row
            || last.checked_add(row)? > bytes.len()
        {
            return None;
        }
        let (red, blue) = match format {
            PixelFormat::Bgra => (2, 0),
            PixelFormat::Rgba => (0, 2),
        };
        Some(Self {
            bytes,
            width,
            height,
            stride,
            red,
            blue,
        })
    }

    pub fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let i = y as usize * self.stride + x as usize * 4;
        [
            self.bytes[i + self.red],
            self.bytes[i + 1],
            self.bytes[i + self.blue],
        ]
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub(crate) fn format(&self) -> PixelFormat {
        if self.red == 2 {
            PixelFormat::Bgra
        } else {
            PixelFormat::Rgba
        }
    }
}

pub struct ChangeGate {
    luma: [u8; COLS * ROWS],
    size: (u32, u32),
}

impl Default for ChangeGate {
    fn default() -> Self {
        Self {
            luma: [0; COLS * ROWS],
            size: (0, 0),
        }
    }
}

impl ChangeGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.size = (0, 0);
    }

    pub fn feed(
        &mut self,
        bytes: &[u8],
        width: u32,
        height: u32,
        bytes_per_row: usize,
        format: PixelFormat,
    ) -> Option<DirtyRegion> {
        self.compare(Pixels::new(bytes, width, height, bytes_per_row, format)?)
    }

    pub(crate) fn compare(&mut self, pixels: Pixels<'_>) -> Option<DirtyRegion> {
        let (w, h) = (pixels.width, pixels.height);
        let first = self.size != (w, h);
        self.size = (w, h);
        let cols = COLS.min(w as usize);
        let rows = ROWS.min(h as usize);
        let mut edges = [0; COLS + 1];
        for (x, edge) in edges[..=cols].iter_mut().enumerate() {
            *edge = (x as u64 * w as u64 / cols as u64) as u32;
        }

        let mut rects: Vec<Rect> = Vec::new();
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        let mut changed = 0u64;
        let mut y0 = 0;
        for row in 0..rows {
            let y1 = ((row + 1) as u64 * h as u64 / rows as u64) as u32;
            let mut start = None;
            for col in 0..cols {
                let (x0, x1) = (edges[col], edges[col + 1]);
                let [r, g, b] = pixels.rgb((x0 + x1) / 2, (y0 + y1) / 2);
                let luma = ((b as u16 * 29 + g as u16 * 150 + r as u16 * 77) >> 8) as u8;
                let old = std::mem::replace(&mut self.luma[row * COLS + col], luma);
                let dirty = first || old != luma;
                if dirty {
                    start.get_or_insert(x0);
                    if col + 1 < cols {
                        continue;
                    }
                }
                if let Some(x) = start.take() {
                    let end = if dirty { x1 } else { x0 };
                    left = left.min(x);
                    right = right.max(end);
                    top = top.min(y0);
                    bottom = y1;
                    let run = Rect::new(x as i32, y0 as i32, end - x, y1 - y0);
                    changed += run.area();
                    if let Some(last) = rects.last_mut()
                        && last.x == run.x
                        && last.w == run.w
                        && last.y as u32 + last.h == y0
                    {
                        last.h += run.h;
                    } else if rects.len() <= MAX_RECTS {
                        rects.push(run);
                    }
                }
            }
            y0 = y1;
        }
        if changed == 0 {
            return None;
        }
        let bounding = Rect::new(left as i32, top as i32, right - left, bottom - top);
        if rects.len() > MAX_RECTS {
            rects.clear();
            rects.push(bounding);
        }
        Some(DirtyRegion {
            rects,
            bounding,
            changed_ratio: changed as f32 / pixels.bounds().area() as f32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_rows_channel_order_and_reset() {
        let mut gate = ChangeGate::new();
        let rgba = [255, 0, 0, 0, 5, 5, 0, 0, 255, 0];
        let bgra = [0, 0, 255, 255, 6, 6, 255, 0, 0, 255];
        let full = gate.feed(&rgba, 1, 2, 6, PixelFormat::Rgba).unwrap();
        assert_eq!(full.changed_ratio, 1.0);
        assert_eq!(full.rects, [Rect::new(0, 0, 1, 2)]);
        assert!(
            gate.feed(&rgba, 1, 2, usize::MAX, PixelFormat::Rgba)
                .is_none()
        );
        assert!(gate.feed(&bgra, 1, 2, 6, PixelFormat::Bgra).is_none());
        let mut gray = bgra;
        gray[..3].fill(76);
        gray[6..9].fill(28);
        assert!(gate.feed(&gray, 1, 2, 6, PixelFormat::Bgra).is_none());
        gate.reset();
        assert_eq!(gate.feed(&bgra, 1, 2, 6, PixelFormat::Bgra), Some(full));
        assert_eq!(
            gate.feed(&bgra, 2, 1, 8, PixelFormat::Bgra)
                .unwrap()
                .changed_ratio,
            1.0
        );
    }

    #[test]
    fn disjoint_changes_use_source_coordinates_and_exclude_clean_area() {
        let mut pixels = vec![0; 512 * 320 * 4];
        let mut gate = ChangeGate::default();
        gate.feed(&pixels, 512, 320, 2048, PixelFormat::Rgba);
        pixels[..16].fill(255);
        pixels[2048..2064].fill(255);
        pixels[(512 * 320 - 2) * 4..].fill(255);
        let dirty = gate
            .feed(&pixels, 512, 320, 2048, PixelFormat::Rgba)
            .unwrap();
        assert_eq!(
            dirty.rects,
            [Rect::new(0, 0, 4, 2), Rect::new(510, 318, 2, 2)]
        );
        assert_eq!(dirty.bounding, Rect::new(0, 0, 512, 320));
        assert_eq!(dirty.changed_ratio, 12.0 / (512.0 * 320.0));
    }
}
