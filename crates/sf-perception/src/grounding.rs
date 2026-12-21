use crate::pipeline::MIN_AX_COVERAGE;
use sf_protocol::{PerceptionPacket, Point, Rect};

pub const DEFAULT_VISION_AX_THRESHOLD: f32 = MIN_AX_COVERAGE;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GroundedTarget {
    pub element: String,
    pub bounds: Rect,
    pub point: Point,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VisionGroundingRequest {
    pub query: String,
    pub crop_bounds: Rect,
    pub tile_jpeg_b64: String,
    pub prompt: String,
}

pub fn needs_vision_grounding(packet: &PerceptionPacket, ax_threshold: f32) -> bool {
    packet.ax_coverage < ax_threshold && packet.tile_jpeg_b64.is_some()
}

pub fn build_grounding_request(
    packet: &PerceptionPacket,
    query: &str,
    ax_threshold: f32,
) -> Option<VisionGroundingRequest> {
    let query = query.trim();
    if query.is_empty() || !needs_vision_grounding(packet, ax_threshold) {
        return None;
    }
    let crop_bounds = packet.tile_bounds?;
    let tile = packet.tile_jpeg_b64.clone()?;
    let prompt = format!(
        "Locate \"{}\" in this {}x{} crop. Reply ONLY with a JSON array of {{\"element\":\"...\",\"bbox\":[x,y,w,h],\"confidence\":0.0-1.0}}; bbox in crop pixels; [] if absent.",
        query.replace('"', "'"),
        crop_bounds.w,
        crop_bounds.h
    );
    Some(VisionGroundingRequest {
        query: query.to_string(),
        crop_bounds,
        tile_jpeg_b64: tile,
        prompt,
    })
}

#[derive(serde::Deserialize)]
struct RawTarget {
    element: String,
    bbox: [f64; 4],
    confidence: f64,
}

fn extract_array(raw: &str) -> Option<&str> {
    let start = raw.find('[')?;
    let end = raw.rfind(']')?;
    (end > start).then(|| &raw[start..=end])
}

fn to_i32(v: f64) -> i32 {
    v.round()
        .clamp(i32::MIN as f64 / 2.0, i32::MAX as f64 / 2.0) as i32
}

fn parse_raw_targets(raw: &str, min_confidence: f32) -> Vec<(String, [f64; 4], f32)> {
    let Some(slice) = extract_array(raw) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(slice) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| serde_json::from_value::<RawTarget>(item).ok())
        .filter_map(|t| {
            let confidence = t.confidence as f32;
            if !t.confidence.is_finite()
                || !(0.0..=1.0).contains(&t.confidence)
                || confidence < min_confidence
                || t.bbox.iter().any(|v| !v.is_finite())
                || t.element.trim().is_empty()
            {
                return None;
            }
            Some((t.element.trim().to_string(), t.bbox, confidence))
        })
        .collect()
}

pub fn parse_grounded_targets(
    raw: &str,
    crop_bounds: Rect,
    min_confidence: f32,
) -> Vec<GroundedTarget> {
    let mut out: Vec<GroundedTarget> = parse_raw_targets(raw, min_confidence)
        .into_iter()
        .filter_map(|(element, [x, y, w, h], confidence)| {
            let x0 = x.max(0.0).min(crop_bounds.w as f64);
            let y0 = y.max(0.0).min(crop_bounds.h as f64);
            let x1 = (x + w.max(0.0)).max(0.0).min(crop_bounds.w as f64);
            let y1 = (y + h.max(0.0)).max(0.0).min(crop_bounds.h as f64);
            let bw = to_i32((x1 - x0).max(0.0)) as u32;
            let bh = to_i32((y1 - y0).max(0.0)) as u32;
            if bw == 0 || bh == 0 {
                return None;
            }
            let bounds = Rect::new(
                crop_bounds.x.saturating_add(to_i32(x0)),
                crop_bounds.y.saturating_add(to_i32(y0)),
                bw,
                bh,
            );
            Some(GroundedTarget {
                element,
                point: bounds.center(),
                bounds,
                confidence,
            })
        })
        .collect();
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    out
}

pub fn parse_grounded_targets_scaled(
    raw: &str,
    crop_bounds_px: Rect,
    encoded_size: [u32; 2],
    display: &sf_protocol::DisplayInfo,
    frame_size: [u32; 2],
    min_confidence: f32,
) -> Vec<GroundedTarget> {
    let [enc_w, enc_h] = encoded_size;
    let [frame_w, frame_h] = frame_size;
    if crop_bounds_px.w == 0
        || crop_bounds_px.h == 0
        || enc_w == 0
        || enc_h == 0
        || frame_w == 0
        || frame_h == 0
        || !display.width_pt.is_finite()
        || !display.height_pt.is_finite()
        || display.width_pt <= 0.0
        || display.height_pt <= 0.0
    {
        return Vec::new();
    }
    let jpeg_to_crop_x = crop_bounds_px.w as f64 / enc_w as f64;
    let jpeg_to_crop_y = crop_bounds_px.h as f64 / enc_h as f64;
    let px_to_pt_x = display.width_pt as f64 / frame_w as f64;
    let px_to_pt_y = display.height_pt as f64 / frame_h as f64;
    let mut out: Vec<GroundedTarget> = parse_raw_targets(raw, min_confidence)
        .into_iter()
        .filter_map(|(element, [x, y, w, h], confidence)| {
            let jx0 = x.max(0.0).min(enc_w as f64);
            let jy0 = y.max(0.0).min(enc_h as f64);
            let jx1 = (x + w.max(0.0)).max(0.0).min(enc_w as f64);
            let jy1 = (y + h.max(0.0)).max(0.0).min(enc_h as f64);
            if jx1 <= jx0 || jy1 <= jy0 {
                return None;
            }
            let frame_x0 = crop_bounds_px.x as f64 + jx0 * jpeg_to_crop_x;
            let frame_y0 = crop_bounds_px.y as f64 + jy0 * jpeg_to_crop_y;
            let frame_x1 = crop_bounds_px.x as f64 + jx1 * jpeg_to_crop_x;
            let frame_y1 = crop_bounds_px.y as f64 + jy1 * jpeg_to_crop_y;
            let pt_x0 = display.origin_x as f64 + frame_x0 * px_to_pt_x;
            let pt_y0 = display.origin_y as f64 + frame_y0 * px_to_pt_y;
            let pt_x1 = display.origin_x as f64 + frame_x1 * px_to_pt_x;
            let pt_y1 = display.origin_y as f64 + frame_y1 * px_to_pt_y;
            let bw = to_i32((pt_x1 - pt_x0).max(0.0)) as u32;
            let bh = to_i32((pt_y1 - pt_y0).max(0.0)) as u32;
            if bw == 0 || bh == 0 {
                return None;
            }
            let bounds = Rect::new(to_i32(pt_x0), to_i32(pt_y0), bw, bh);
            Some(GroundedTarget {
                element,
                point: bounds.center(),
                bounds,
                confidence,
            })
        })
        .collect();
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    out
}

pub fn render_grounded_ir(targets: &[GroundedTarget]) -> String {
    targets
        .iter()
        .enumerate()
        .map(|(i, t)| {
            format!(
                "@v{} \"{}\" [{},{},{},{}] ({:.2})",
                i + 1,
                t.element.replace('"', "'"),
                t.bounds.x,
                t.bounds.y,
                t.bounds.w,
                t.bounds.h,
                t.confidence
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_protocol::{PerceptionTier, UiDelta};

    fn packet(coverage: f32, tile: bool) -> PerceptionPacket {
        PerceptionPacket {
            tier: PerceptionTier::DirtyTileVision,
            delta: UiDelta::Unchanged {
                seq: 1,
                hash: String::new(),
            },
            dirty_rects: vec![],
            tile_jpeg_b64: tile.then(|| "QUJD".to_string()),
            tile_bounds: tile.then(|| Rect::new(100, 200, 400, 300)),
            tile_encoded_size: None,
            ax_coverage: coverage,
            estimated_tokens: 0,
            baseline_video_tokens: 0,
        }
    }

    #[test]
    fn healthy_ax_never_grounds() {
        let p = packet(0.8, true);
        assert!(!needs_vision_grounding(&p, DEFAULT_VISION_AX_THRESHOLD));
        assert!(build_grounding_request(&p, "Play", DEFAULT_VISION_AX_THRESHOLD).is_none());
        let edge = packet(0.35, true);
        assert!(!needs_vision_grounding(&edge, DEFAULT_VISION_AX_THRESHOLD));
    }

    #[test]
    fn sparse_ax_builds_compact_request() {
        let p = packet(0.1, true);
        assert!(needs_vision_grounding(&p, DEFAULT_VISION_AX_THRESHOLD));
        let r = build_grounding_request(&p, " Play button ", DEFAULT_VISION_AX_THRESHOLD).unwrap();
        assert_eq!(r.crop_bounds, Rect::new(100, 200, 400, 300));
        assert_eq!(r.query, "Play button");
        assert!(r.prompt.contains("Play button") && r.prompt.contains("JSON array"));
        assert!(r.prompt.len() < 300);
        assert!(build_grounding_request(&p, "  ", 0.35).is_none());
        assert!(!needs_vision_grounding(&packet(0.1, false), 0.35));
        assert!(build_grounding_request(&packet(0.1, false), "Play", 0.35).is_none());
    }

    #[test]
    fn parse_translates_filters_and_sorts() {
        let raw = "Here:\n```json\n[{\"element\":\"Low\",\"bbox\":[0,0,10,10],\"confidence\":0.2},{\"element\":\"Play\",\"bbox\":[10,20,40,20],\"confidence\":0.7},{\"element\":\"Exit\",\"bbox\":[50,60,20,20],\"confidence\":0.94},{\"element\":\"Bad\",\"bbox\":[0,0,5,5],\"confidence\":1.5}]\n```";
        let t = parse_grounded_targets(raw, Rect::new(100, 200, 400, 300), 0.5);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].element, "Exit");
        assert_eq!(t[0].bounds, Rect::new(150, 260, 20, 20));
        assert_eq!(t[0].point, Point { x: 160, y: 270 });
        assert_eq!(t[1].bounds, Rect::new(110, 220, 40, 20));
        assert_eq!(t[1].point, Point { x: 130, y: 230 });
    }

    #[test]
    fn parse_clamps_and_survives_garbage() {
        let crop = Rect::new(0, 0, 100, 100);
        let t = parse_grounded_targets(
            "[{\"element\":\"A\",\"bbox\":[90,90,50,50],\"confidence\":0.9}]",
            crop,
            0.5,
        );
        assert_eq!(t[0].bounds, Rect::new(90, 90, 10, 10));
        for bad in [
            "",
            "nope",
            "[",
            "][",
            "[{\"element\":1}]",
            "[1,2]",
            "{\"a\":[}",
        ] {
            assert!(parse_grounded_targets(bad, crop, 0.0).is_empty());
        }
    }

    #[test]
    fn render_is_compact() {
        let t = parse_grounded_targets(
            "[{\"element\":\"Exit\",\"bbox\":[50,60,20,20],\"confidence\":0.94},{\"element\":\"Play\",\"bbox\":[1,2,3,4],\"confidence\":0.5}]",
            Rect::new(100, 200, 400, 300),
            0.0,
        );
        assert_eq!(
            render_grounded_ir(&t),
            "@v1 \"Exit\" [150,260,20,20] (0.94)\n@v2 \"Play\" [101,202,3,4] (0.50)"
        );
        assert_eq!(render_grounded_ir(&[]), "");
    }

    #[test]
    fn scaled_grounding_maps_retina_downscaled_and_zoomed_crops_with_origin() {
        let display = sf_protocol::DisplayInfo {
            id: 2,
            width_px: 2880,
            height_px: 1800,
            width_pt: 1440.0,
            height_pt: 900.0,
            scale_factor: 2.0,
            origin_x: -1440,
            origin_y: 100,
        };
        let raw = "[{\"element\":\"Play\",\"bbox\":[100,50,80,40],\"confidence\":0.92},{\"element\":\"Low\",\"bbox\":[10,10,20,20],\"confidence\":0.2}]";
        let targets = parse_grounded_targets_scaled(
            raw,
            Rect::new(200, 400, 1600, 1000),
            [800, 500],
            &display,
            [2880, 1800],
            0.5,
        );
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].element, "Play");
        assert_eq!(targets[0].bounds, Rect::new(-1240, 350, 80, 40));
        assert_eq!(targets[0].point, Point { x: -1200, y: 370 });

        let zoomed = parse_grounded_targets_scaled(
            "[{\"element\":\"Icon\",\"bbox\":[40,80,80,40],\"confidence\":0.88}]",
            Rect::new(400, 200, 100, 100),
            [400, 400],
            &display,
            [2880, 1800],
            0.5,
        );
        assert_eq!(zoomed.len(), 1);
        assert_eq!(zoomed[0].bounds, Rect::new(-1235, 210, 10, 5));
    }

    #[test]
    fn scaled_grounding_guards_zero_and_degenerate_inputs() {
        let disp = sf_protocol::DisplayInfo::default();
        let raw = "[{\"element\":\"OK\",\"bbox\":[10,10,20,20],\"confidence\":0.9}]";
        let crop = Rect::new(0, 0, 200, 200);
        assert!(parse_grounded_targets_scaled(raw, Rect::new(0, 0, 0, 200), [100, 100], &disp, [1280, 800], 0.5).is_empty());
        assert!(parse_grounded_targets_scaled(raw, crop, [0, 100], &disp, [1280, 800], 0.5).is_empty());
        assert!(parse_grounded_targets_scaled(raw, crop, [100, 100], &disp, [0, 800], 0.5).is_empty());
        let bad_disp = sf_protocol::DisplayInfo {
            width_pt: 0.0,
            ..disp.clone()
        };
        assert!(parse_grounded_targets_scaled(raw, crop, [100, 100], &bad_disp, [1280, 800], 0.5).is_empty());
        let nan_disp = sf_protocol::DisplayInfo {
            height_pt: f32::NAN,
            ..disp
        };
        assert!(parse_grounded_targets_scaled(raw, crop, [100, 100], &nan_disp, [1280, 800], 0.5).is_empty());
    }
}
