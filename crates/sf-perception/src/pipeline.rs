use crate::change_gate::{ChangeGate, PixelFormat, Pixels};
use crate::{ax_coverage, diff_trees, normalize_and_hash, render_delta, tile};
use anyhow::{Context, Result};
use sf_protocol::{PerceptionPacket, PerceptionTier, Rect, UiDelta, UiRole, UiTreeSnapshot};

pub const SKYDIVE_TOKENS_PER_SECOND: usize = 1200;
pub const FREEFALL_TOKENS_PER_TURN: usize = 1400;
pub const MIN_AX_COVERAGE: f32 = 0.35;
const KEYFRAME_THRESHOLD: f32 = 0.45;
const MAX_EDGE: u32 = 1280;
const JPEG_QUALITY: u8 = 80;
const WINDOW_PAD_PT: f64 = 8.0;

pub fn active_window_crop(tree: &UiTreeSnapshot, frame_w: u32, frame_h: u32) -> Option<Rect> {
    if frame_w == 0 || frame_h == 0 {
        return None;
    }
    let disp = &tree.display;
    if !disp.width_pt.is_finite()
        || !disp.height_pt.is_finite()
        || disp.width_pt <= 0.0
        || disp.height_pt <= 0.0
    {
        return None;
    }
    let win = tree
        .nodes
        .iter()
        .filter(|n| matches!(n.role, UiRole::Window | UiRole::Dialog) && n.bounds.area() > 0)
        .max_by_key(|n| (n.focused, n.bounds.area()))?;
    let sx = frame_w as f64 / disp.width_pt as f64;
    let sy = frame_h as f64 / disp.height_pt as f64;
    let x0_pt = (win.bounds.x as f64 - disp.origin_x as f64) - WINDOW_PAD_PT;
    let y0_pt = (win.bounds.y as f64 - disp.origin_y as f64) - WINDOW_PAD_PT;
    let x1_pt =
        (win.bounds.x as f64 + win.bounds.w as f64 - disp.origin_x as f64) + WINDOW_PAD_PT;
    let y1_pt =
        (win.bounds.y as f64 + win.bounds.h as f64 - disp.origin_y as f64) + WINDOW_PAD_PT;
    let px0 = (x0_pt * sx).floor().clamp(0.0, frame_w as f64) as i32;
    let py0 = (y0_pt * sy).floor().clamp(0.0, frame_h as f64) as i32;
    let px1 = (x1_pt * sx).ceil().clamp(0.0, frame_w as f64) as i32;
    let py1 = (y1_pt * sy).ceil().clamp(0.0, frame_h as f64) as i32;
    if px1 <= px0 || py1 <= py0 {
        return None;
    }
    let rect = Rect::new(px0, py0, (px1 - px0) as u32, (py1 - py0) as u32);
    let frame_area = frame_w as u128 * frame_h as u128;
    if rect.area() as u128 * 100 >= frame_area * 85 {
        return None;
    }
    Some(rect)
}

#[derive(Clone, Copy)]
pub struct RawFrameInput<'a> {
    pub bytes: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub bytes_per_row: usize,
    pub format: PixelFormat,
    pub timestamp_ms: i64,
}

impl<'a> RawFrameInput<'a> {
    fn pixels(self) -> Result<Pixels<'a>> {
        Pixels::new(
            self.bytes,
            self.width,
            self.height,
            self.bytes_per_row,
            self.format,
        )
        .context("invalid frame layout")
    }
}

#[derive(Default)]
pub struct PerceptionEngine {
    previous: Option<UiTreeSnapshot>,
    gate: ChangeGate,
    last_ms: Option<i64>,
}

impl PerceptionEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process(
        &mut self,
        tree: UiTreeSnapshot,
        frame: Option<RawFrameInput<'_>>,
        force_vision: bool,
    ) -> Result<(PerceptionPacket, String)> {
        self.process_with_crop(tree, frame, force_vision, None)
    }

    pub fn process_with_crop(
        &mut self,
        tree: UiTreeSnapshot,
        frame: Option<RawFrameInput<'_>>,
        force_vision: bool,
        crop_override: Option<Rect>,
    ) -> Result<(PerceptionPacket, String)> {
        let pixels = frame.map(RawFrameInput::pixels).transpose()?;
        let tree = normalize_and_hash(tree);
        let delta = match &self.previous {
            Some(prev) => diff_trees(prev, &tree),
            None => UiDelta::Full(tree.clone()),
        };
        let unchanged = matches!(delta, UiDelta::Unchanged { .. });
        let text = if unchanged {
            String::new()
        } else {
            render_delta(&delta)
        };
        let coverage = ax_coverage(&tree);
        let now = frame.map_or(tree.timestamp_ms, |input| input.timestamp_ms);
        let elapsed = self
            .last_ms
            .map_or(1000, |last| now.saturating_sub(last).max(0) as u128);
        let video_tokens = elapsed * SKYDIVE_TOKENS_PER_SECOND as u128 / 1000;
        let mut packet = PerceptionPacket {
            tier: PerceptionTier::SemanticDiff,
            delta,
            dirty_rects: Vec::new(),
            tile_jpeg_b64: None,
            tile_bounds: None,
            tile_encoded_size: None,
            ax_coverage: coverage,
            estimated_tokens: text.len().div_ceil(4),
            baseline_video_tokens: video_tokens.min(usize::MAX as u128) as usize,
        };
        if let Some(pixels) = pixels {
            let dirty = self.gate.compare(pixels);
            if force_vision || (dirty.is_some() && (unchanged || coverage < MIN_AX_COVERAGE)) {
                let crop = match crop_override {
                    Some(rect) => {
                        packet.tier = PerceptionTier::DirtyTileVision;
                        rect
                    }
                    None => match &dirty {
                        Some(region) if region.changed_ratio <= KEYFRAME_THRESHOLD => {
                            packet.tier = PerceptionTier::DirtyTileVision;
                            region.bounding
                        }
                        _ => {
                            packet.tier = PerceptionTier::FullKeyframe;
                            pixels.bounds()
                        }
                    },
                };
                let (jpeg, bounds, encoded_size) =
                    tile::encode_sized(pixels, crop, MAX_EDGE, JPEG_QUALITY)
                        .inspect_err(|_| self.gate.reset())?;
                let cost = (bounds.area() as u128 * FREEFALL_TOKENS_PER_TURN as u128)
                    .div_ceil(pixels.bounds().area() as u128);
                packet.estimated_tokens += cost as usize;
                packet.tile_jpeg_b64 = Some(jpeg);
                packet.tile_bounds = Some(bounds);
                packet.tile_encoded_size = Some(encoded_size);
            }
            if let Some(region) = dirty {
                packet.dirty_rects = region.rects;
            }
        }
        self.previous = Some(tree);
        self.last_ms = Some(now);
        Ok((packet, text))
    }
}
