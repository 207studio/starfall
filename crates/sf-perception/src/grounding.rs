use crate::pipeline::MIN_AX_COVERAGE;
use crate::transform::DisplayTransform;
use sf_protocol::{DisplayInfo, PerceptionPacket, Point, Rect};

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
    pub encoded_size: [u32; 2],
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
    let encoded_size = packet.tile_encoded_size?;
    let tile = packet.tile_jpeg_b64.clone()?;
    let [width, height] = encoded_size;
    let prompt = format!(
        "Locate \"{}\" in this {width}x{height} image. Reply ONLY with a JSON array of {{\"element\":\"...\",\"bbox\":[x,y,w,h],\"confidence\":0.0-1.0}}; bbox in pixels of this {width}x{height} image; [] if absent.",
        query.replace('"', "'")
    );
    Some(VisionGroundingRequest {
        query: query.to_string(),
        crop_bounds,
        encoded_size,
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

pub fn parse_grounded_targets_scaled(
    raw: &str,
    request: &VisionGroundingRequest,
    display: &DisplayInfo,
    frame_size: [u32; 2],
    min_confidence: f32,
) -> Vec<GroundedTarget> {
    let crop = request.crop_bounds;
    let [enc_w, enc_h] = request.encoded_size;
    let Some(transform) = DisplayTransform::new(display, frame_size) else {
        return Vec::new();
    };
    if crop.area() == 0 || enc_w == 0 || enc_h == 0 {
        return Vec::new();
    }
    let jpeg_to_crop_x = crop.w as f64 / enc_w as f64;
    let jpeg_to_crop_y = crop.h as f64 / enc_h as f64;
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
            let bounds = transform.display_rect([
                crop.x as f64 + jx0 * jpeg_to_crop_x,
                crop.y as f64 + jy0 * jpeg_to_crop_y,
                crop.x as f64 + jx1 * jpeg_to_crop_x,
                crop.y as f64 + jy1 * jpeg_to_crop_y,
            ]);
            if bounds.area() == 0 {
                return None;
            }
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
            tile_encoded_size: tile.then_some([400, 300]),
            ax_coverage: coverage,
            estimated_tokens: 0,
            baseline_video_tokens: 0,
        }
    }

    fn request(crop_bounds: Rect, encoded_size: [u32; 2]) -> VisionGroundingRequest {
        let mut p = packet(0.1, true);
        p.tile_bounds = Some(crop_bounds);
        p.tile_encoded_size = Some(encoded_size);
        build_grounding_request(&p, "Play", DEFAULT_VISION_AX_THRESHOLD).unwrap()
    }

    fn parse_unscaled(raw: &str, crop: Rect, min_confidence: f32) -> Vec<GroundedTarget> {
        parse_grounded_targets_scaled(
            raw,
            &request(crop, [crop.w, crop.h]),
            &DisplayInfo::default(),
            [1280, 800],
            min_confidence,
        )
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
        let unsized_tile = PerceptionPacket {
            tile_encoded_size: None,
            ..p
        };
        assert!(build_grounding_request(&unsized_tile, "Play", 0.35).is_none());
    }

    #[test]
    fn downscaled_crop_prompts_in_encoded_pixels_and_round_trips_to_display_points() {
        let display = DisplayInfo {
            id: 2,
            width_px: 2880,
            height_px: 1800,
            width_pt: 1440.0,
            height_pt: 900.0,
            scale_factor: 2.0,
            origin_x: -1440,
            origin_y: 100,
        };
        let req = request(Rect::new(0, 0, 2880, 1800), [1280, 800]);
        assert!(req.prompt.contains("1280x800"));
        assert!(!req.prompt.contains("2880") && !req.prompt.contains("1800"));
        let targets = parse_grounded_targets_scaled(
            "[{\"element\":\"Play\",\"bbox\":[640,400,128,80],\"confidence\":0.9}]",
            &req,
            &display,
            [2880, 1800],
            0.5,
        );
        assert_eq!(targets[0].bounds, Rect::new(-720, 550, 144, 90));
        assert_eq!(targets[0].point, Point { x: -648, y: 595 });
    }

    #[test]
    fn parse_translates_filters_and_sorts() {
        let raw = "Here:\n```json\n[{\"element\":\"Low\",\"bbox\":[0,0,10,10],\"confidence\":0.2},{\"element\":\"Play\",\"bbox\":[10,20,40,20],\"confidence\":0.7},{\"element\":\"Exit\",\"bbox\":[50,60,20,20],\"confidence\":0.94},{\"element\":\"Bad\",\"bbox\":[0,0,5,5],\"confidence\":1.5}]\n```";
        let t = parse_unscaled(raw, Rect::new(100, 200, 400, 300), 0.5);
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
        let t = parse_unscaled(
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
            assert!(parse_unscaled(bad, crop, 0.0).is_empty());
        }
    }

    #[test]
    fn render_is_compact() {
        let t = parse_unscaled(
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
            &request(Rect::new(200, 400, 1600, 1000), [800, 500]),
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
            &request(Rect::new(400, 200, 100, 100), [400, 400]),
            &display,
            [2880, 1800],
            0.5,
        );
        assert_eq!(zoomed.len(), 1);
        assert_eq!(zoomed[0].bounds, Rect::new(-1235, 210, 10, 5));
    }

    #[test]
    fn scaled_grounding_guards_zero_and_degenerate_inputs() {
        let disp = DisplayInfo::default();
        let raw = "[{\"element\":\"OK\",\"bbox\":[10,10,20,20],\"confidence\":0.9}]";
        let good = request(Rect::new(0, 0, 200, 200), [100, 100]);
        let parse = |req: &VisionGroundingRequest, display: &DisplayInfo, frame: [u32; 2]| {
            parse_grounded_targets_scaled(raw, req, display, frame, 0.5)
        };
        assert_eq!(parse(&good, &disp, [1280, 800]).len(), 1);
        let flat_crop = request(Rect::new(0, 0, 0, 200), [100, 100]);
        assert!(parse(&flat_crop, &disp, [1280, 800]).is_empty());
        let flat_tile = request(Rect::new(0, 0, 200, 200), [0, 100]);
        assert!(parse(&flat_tile, &disp, [1280, 800]).is_empty());
        assert!(parse(&good, &disp, [0, 800]).is_empty());
        let bad_disp = DisplayInfo {
            width_pt: 0.0,
            ..disp
        };
        assert!(parse(&good, &bad_disp, [1280, 800]).is_empty());
    }
}
