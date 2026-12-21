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

pub fn parse_grounded_targets(
    raw: &str,
    crop_bounds: Rect,
    min_confidence: f32,
) -> Vec<GroundedTarget> {
    let Some(slice) = extract_array(raw) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(slice) else {
        return Vec::new();
    };
    let mut out: Vec<GroundedTarget> = items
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
            let [x, y, w, h] = t.bbox;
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
                element: t.element.trim().to_string(),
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
}
