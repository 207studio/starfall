use crate::change_gate::{PixelFormat, Pixels};
use crate::tile;
use anyhow::{Context, Result};
use image::RgbImage;
use sf_protocol::{Point, Rect, UiNode, UiRole, UiTreeSnapshot};
use std::fmt::Write;

const DEFAULT_MAX_MARKS: usize = 36;
const GRID_COLS: u32 = 4;
const GRID_ROWS: u32 = 3;
const GLYPH_W: u32 = 5;
const GLYPH_H: u32 = 7;
const GLYPH_GAP: u32 = 1;
const BADGE_BG: [u8; 3] = [18, 20, 26];
const BADGE_FG: [u8; 3] = [255, 255, 255];
const GRID_LIGHT: [u8; 3] = [232, 236, 240];
const GRID_DARK: [u8; 3] = [28, 32, 38];

const PALETTE: [[u8; 3]; 6] = [
    [255, 59, 48],
    [0, 199, 190],
    [255, 204, 0],
    [191, 90, 242],
    [52, 199, 89],
    [255, 149, 0],
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SomMark {
    pub id: u32,
    pub mark_id: String,
    pub ref_id: Option<String>,
    pub role: UiRole,
    pub name: String,
    pub bounds: Rect,
    pub center: Point,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SomOverlayResult {
    pub jpeg_b64: String,
    pub crop_bounds_px: Rect,
    pub encoded_size: [u32; 2],
    pub marks: Vec<SomMark>,
    pub grid_mode: bool,
}

impl Default for SomOverlayResult {
    fn default() -> Self {
        Self {
            jpeg_b64: String::new(),
            crop_bounds_px: Rect::new(0, 0, 0, 0),
            encoded_size: [0, 0],
            marks: Vec::new(),
            grid_mode: false,
        }
    }
}

#[derive(Clone, Copy)]
struct EncBox {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

fn glyph(ch: char) -> Option<[u8; 7]> {
    match ch {
        '0' => Some([
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ]),
        '1' => Some([
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ]),
        '2' => Some([
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ]),
        '3' => Some([
            0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110,
        ]),
        '4' => Some([
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ]),
        '5' => Some([
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ]),
        '6' => Some([
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ]),
        '7' => Some([
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ]),
        '8' => Some([
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ]),
        '9' => Some([
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ]),
        'A' => Some([
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ]),
        'B' => Some([
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ]),
        'C' => Some([
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ]),
        'D' => Some([
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ]),
        _ => None,
    }
}

fn put_px(buf: &mut [u8], w: usize, h: usize, x: u32, y: u32, rgb: [u8; 3]) {
    let (xi, yi) = (x as usize, y as usize);
    if xi < w && yi < h {
        let off = (yi * w + xi) * 3;
        buf[off] = rgb[0];
        buf[off + 1] = rgb[1];
        buf[off + 2] = rgb[2];
    }
}

fn draw_box_outline(img: &mut RgbImage, b: EncBox, color: [u8; 3]) {
    if b.x1 <= b.x0 || b.y1 <= b.y0 {
        return;
    }
    let (w, h) = (img.width() as usize, img.height() as usize);
    let buf = img.as_mut();
    let last_x = b.x1 - 1;
    let last_y = b.y1 - 1;
    for x in b.x0..b.x1 {
        put_px(buf, w, h, x, b.y0, color);
        put_px(buf, w, h, x, last_y, color);
    }
    for y in b.y0..b.y1 {
        put_px(buf, w, h, b.x0, y, color);
        put_px(buf, w, h, last_x, y, color);
    }
}

fn pill_size(label: &str) -> (u32, u32) {
    let chars = label.chars().count() as u32;
    let text_w = chars * GLYPH_W + chars.saturating_sub(1) * GLYPH_GAP;
    (text_w + 6, GLYPH_H + 4)
}

fn rects_overlap(a: (u32, u32, u32, u32), b: (u32, u32, u32, u32)) -> bool {
    a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
}

fn clamp_pill(x: u32, y: u32, pw: u32, ph: u32, out_w: u32, out_h: u32) -> (u32, u32) {
    (
        x.min(out_w.saturating_sub(pw)),
        y.min(out_h.saturating_sub(ph)),
    )
}

fn draw_pill(img: &mut RgbImage, x0: u32, y0: u32, label: &str, border: [u8; 3]) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let buf = img.as_mut();
    let (pw, ph) = pill_size(label);
    let x1 = x0.saturating_add(pw);
    let y1 = y0.saturating_add(ph);
    for y in y0..y1 {
        for x in x0..x1 {
            let is_border = x == x0 || x + 1 == x1 || y == y0 || y + 1 == y1;
            put_px(buf, w, h, x, y, if is_border { border } else { BADGE_BG });
        }
    }
    let mut cx = x0 + 3;
    let cy = y0 + 2;
    for ch in label.chars() {
        if let Some(rows) = glyph(ch) {
            for (dy, bits) in rows.iter().enumerate() {
                for dx in 0..GLYPH_W {
                    if (bits >> (GLYPH_W - 1 - dx)) & 1 == 1 {
                        put_px(buf, w, h, cx + dx, cy + dy as u32, BADGE_FG);
                    }
                }
            }
        }
        cx += GLYPH_W + GLYPH_GAP;
    }
}

fn draw_grid_dividers(img: &mut RgbImage) {
    let (w, h) = (img.width(), img.height());
    let (wu, hu) = (w as usize, h as usize);
    let buf = img.as_mut();
    for col in 1..GRID_COLS {
        let x = (col as u64 * w as u64 / GRID_COLS as u64) as u32;
        for y in 0..h {
            if (y / 4) % 2 == 0 {
                let color = if (y / 2) % 2 == 0 {
                    GRID_LIGHT
                } else {
                    GRID_DARK
                };
                put_px(buf, wu, hu, x, y, color);
            }
        }
    }
    for row in 1..GRID_ROWS {
        let y = (row as u64 * h as u64 / GRID_ROWS as u64) as u32;
        for x in 0..w {
            if (x / 4) % 2 == 0 {
                let color = if (x / 2) % 2 == 0 {
                    GRID_LIGHT
                } else {
                    GRID_DARK
                };
                put_px(buf, wu, hu, x, y, color);
            }
        }
    }
}

fn to_i32(v: f64) -> i32 {
    v.round()
        .clamp(i32::MIN as f64 / 2.0, i32::MAX as f64 / 2.0) as i32
}

fn candidate_tier(node: &UiNode) -> Option<u8> {
    if node.secure || !node.enabled || node.bounds.area() == 0 {
        return None;
    }
    if matches!(
        node.role,
        UiRole::Window | UiRole::Group | UiRole::ScrollArea
    ) {
        return None;
    }
    if node.role.is_interactive() {
        Some(0)
    } else if !node.name.trim().is_empty() {
        Some(1)
    } else {
        None
    }
}

fn place_pill(
    enc: EncBox,
    pw: u32,
    ph: u32,
    out_w: u32,
    out_h: u32,
    placed: &mut Vec<(u32, u32, u32, u32)>,
) -> Option<(u32, u32)> {
    let candidates = [
        (enc.x0, enc.y0),
        (enc.x0, enc.y0.saturating_sub(ph)),
        (enc.x0.saturating_add(pw + 1), enc.y0),
        (enc.x0, enc.y0.saturating_add(ph + 1)),
        (enc.x1.saturating_sub(pw), enc.y0),
        (enc.x0, enc.y1.saturating_sub(ph)),
    ];
    for (cx, cy) in candidates {
        let (px, py) = clamp_pill(cx, cy, pw, ph, out_w, out_h);
        let rect = (px, py, px.saturating_add(pw), py.saturating_add(ph));
        if !placed.iter().any(|&other| rects_overlap(rect, other)) {
            placed.push(rect);
            return Some((px, py));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub fn encode_som_overlay(
    bytes: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: usize,
    format: PixelFormat,
    crop_px: Rect,
    tree: &UiTreeSnapshot,
    max_edge: u32,
    quality: u8,
    max_marks: usize,
) -> Result<SomOverlayResult> {
    let pixels =
        Pixels::new(bytes, width, height, bytes_per_row, format).context("invalid frame layout")?;
    let (mut image, crop_bounds_px) = tile::crop_and_downscale(pixels, crop_px, max_edge)?;
    let (out_w, out_h) = (image.width(), image.height());
    let cap = if max_marks == 0 {
        DEFAULT_MAX_MARKS
    } else {
        max_marks
    };

    let disp = &tree.display;
    let pt_w = if disp.width_pt.is_finite() && disp.width_pt > 0.0 {
        disp.width_pt as f64
    } else {
        width as f64
    };
    let pt_h = if disp.height_pt.is_finite() && disp.height_pt > 0.0 {
        disp.height_pt as f64
    } else {
        height as f64
    };
    let pt_to_px_x = width as f64 / pt_w;
    let pt_to_px_y = height as f64 / pt_h;
    let px_to_pt_x = pt_w / width as f64;
    let px_to_pt_y = pt_h / height as f64;

    let crop_x0 = crop_bounds_px.x as f64;
    let crop_y0 = crop_bounds_px.y as f64;
    let crop_x1 = crop_x0 + crop_bounds_px.w as f64;
    let crop_y1 = crop_y0 + crop_bounds_px.h as f64;
    let crop_to_enc_x = out_w as f64 / crop_bounds_px.w as f64;
    let crop_to_enc_y = out_h as f64 / crop_bounds_px.h as f64;

    let mut selected: Vec<(u8, &UiNode, EncBox)> = tree
        .nodes
        .iter()
        .filter_map(|node| {
            let tier = candidate_tier(node)?;
            let fx0 = (node.bounds.x as f64 - disp.origin_x as f64) * pt_to_px_x;
            let fy0 = (node.bounds.y as f64 - disp.origin_y as f64) * pt_to_px_y;
            let fx1 = fx0 + node.bounds.w as f64 * pt_to_px_x;
            let fy1 = fy0 + node.bounds.h as f64 * pt_to_px_y;
            let ix0 = fx0.max(crop_x0);
            let iy0 = fy0.max(crop_y0);
            let ix1 = fx1.min(crop_x1);
            let iy1 = fy1.min(crop_y1);
            if ix1 <= ix0 || iy1 <= iy0 {
                return None;
            }
            let ex0 = ((ix0 - crop_x0) * crop_to_enc_x)
                .floor()
                .clamp(0.0, (out_w - 1) as f64) as u32;
            let ey0 = ((iy0 - crop_y0) * crop_to_enc_y)
                .floor()
                .clamp(0.0, (out_h - 1) as f64) as u32;
            let ex1 = (((ix1 - crop_x0) * crop_to_enc_x).ceil() as u32)
                .max(ex0 + 1)
                .min(out_w);
            let ey1 = (((iy1 - crop_y0) * crop_to_enc_y).ceil() as u32)
                .max(ey0 + 1)
                .min(out_h);
            Some((
                tier,
                node,
                EncBox {
                    x0: ex0,
                    y0: ey0,
                    x1: ex1,
                    y1: ey1,
                },
            ))
        })
        .collect();

    selected.sort_by(|a, b| {
        (a.0, a.1.bounds.y.div_euclid(8), a.1.bounds.x, a.1.ref_id.as_str()).cmp(&(
            b.0,
            b.1.bounds.y.div_euclid(8),
            b.1.bounds.x,
            b.1.ref_id.as_str(),
        ))
    });
    selected.truncate(cap);

    let mut marks = Vec::new();
    let grid_mode = selected.is_empty();

    if grid_mode {
        draw_grid_dividers(&mut image);
        for row in 0..GRID_ROWS {
            for col in 0..GRID_COLS {
                let id = row * GRID_COLS + col + 1;
                let col_ch = (b'A' + col as u8) as char;
                let name = format!("Grid {col_ch}{}", row + 1);
                let c_x0 = crop_x0 + (col as f64 * crop_bounds_px.w as f64) / GRID_COLS as f64;
                let c_x1 =
                    crop_x0 + ((col + 1) as f64 * crop_bounds_px.w as f64) / GRID_COLS as f64;
                let c_y0 = crop_y0 + (row as f64 * crop_bounds_px.h as f64) / GRID_ROWS as f64;
                let c_y1 =
                    crop_y0 + ((row + 1) as f64 * crop_bounds_px.h as f64) / GRID_ROWS as f64;
                let pt_x0 = to_i32(disp.origin_x as f64 + c_x0 * px_to_pt_x);
                let pt_x1 = to_i32(disp.origin_x as f64 + c_x1 * px_to_pt_x);
                let pt_y0 = to_i32(disp.origin_y as f64 + c_y0 * px_to_pt_y);
                let pt_y1 = to_i32(disp.origin_y as f64 + c_y1 * px_to_pt_y);
                let bounds = Rect::new(
                    pt_x0,
                    pt_y0,
                    pt_x1.saturating_sub(pt_x0).max(1) as u32,
                    pt_y1.saturating_sub(pt_y0).max(1) as u32,
                );
                let label = id.to_string();
                let (pw, ph) = pill_size(&label);
                let enc_cx = ((col as u64 * 2 + 1) * out_w as u64 / (GRID_COLS as u64 * 2)) as u32;
                let enc_cy = ((row as u64 * 2 + 1) * out_h as u64 / (GRID_ROWS as u64 * 2)) as u32;
                let (px, py) = clamp_pill(
                    enc_cx.saturating_sub(pw / 2),
                    enc_cy.saturating_sub(ph / 2),
                    pw,
                    ph,
                    out_w,
                    out_h,
                );
                let color = PALETTE[(id as usize - 1) % PALETTE.len()];
                draw_pill(&mut image, px, py, &label, color);
                marks.push(SomMark {
                    id,
                    mark_id: format!("@m{id}"),
                    ref_id: None,
                    role: UiRole::Unknown,
                    name,
                    bounds,
                    center: bounds.center(),
                });
            }
        }
    } else {
        for (idx, (_, _, enc)) in selected.iter().enumerate() {
            draw_box_outline(&mut image, *enc, PALETTE[idx % PALETTE.len()]);
        }
        let mut placed = Vec::with_capacity(selected.len());
        for (idx, (_, node, enc)) in selected.into_iter().enumerate() {
            let id = (idx + 1) as u32;
            let label = id.to_string();
            let (pw, ph) = pill_size(&label);
            let color = PALETTE[idx % PALETTE.len()];
            if let Some((px, py)) = place_pill(enc, pw, ph, out_w, out_h, &mut placed) {
                draw_pill(&mut image, px, py, &label, color);
            }
            marks.push(SomMark {
                id,
                mark_id: format!("@m{id}"),
                ref_id: Some(node.ref_id.clone()),
                role: node.role,
                name: node.name.clone(),
                bounds: node.bounds,
                center: node.bounds.center(),
            });
        }
    }

    let jpeg_b64 = tile::encode_jpeg_b64(&image, quality)?;
    Ok(SomOverlayResult {
        jpeg_b64,
        crop_bounds_px,
        encoded_size: [out_w, out_h],
        marks,
        grid_mode,
    })
}

fn sanitize_name(s: &str) -> String {
    let mut cleaned = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            match ch {
                '"' => cleaned.push_str("\\\""),
                '\\' => cleaned.push_str("\\\\"),
                c => cleaned.push(c),
            }
            prev_space = false;
        }
    }
    cleaned.trim().to_string()
}

pub fn render_som_legend(marks: &[SomMark]) -> String {
    let mut out = String::new();
    for mark in marks {
        if !out.is_empty() {
            out.push('\n');
        }
        let b = mark.bounds;
        match mark.ref_id.as_deref() {
            Some(ref_id) => {
                let name = sanitize_name(&mark.name);
                if name.is_empty() {
                    write!(
                        out,
                        "{} ({}) {} [{},{},{},{}]",
                        mark.mark_id,
                        ref_id.escape_debug(),
                        mark.role.short_tag(),
                        b.x,
                        b.y,
                        b.w,
                        b.h
                    )
                    .unwrap();
                } else {
                    write!(
                        out,
                        "{} ({}) {} \"{}\" [{},{},{},{}]",
                        mark.mark_id,
                        ref_id.escape_debug(),
                        mark.role.short_tag(),
                        name,
                        b.x,
                        b.y,
                        b.w,
                        b.h
                    )
                    .unwrap();
                }
            }
            None => {
                let raw = mark.name.strip_prefix("Grid ").unwrap_or(&mark.name);
                let label = sanitize_name(raw);
                write!(
                    out,
                    "{} grid \"{}\" [{},{},{},{}]",
                    mark.mark_id, label, b.x, b.y, b.w, b.h
                )
                .unwrap();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sf_protocol::DisplayInfo;

    fn mk_node(id: &str, role: UiRole, name: &str, bounds: Rect) -> UiNode {
        UiNode {
            ref_id: id.into(),
            role,
            name: name.into(),
            value: None,
            bounds,
            enabled: true,
            focused: false,
            secure: false,
            actions: vec![],
            children_count: 0,
            parent: None,
            depth: 0,
        }
    }

    fn mk_tree(display: DisplayInfo, nodes: Vec<UiNode>) -> UiTreeSnapshot {
        UiTreeSnapshot {
            epoch: 1,
            seq: 1,
            timestamp_ms: 0,
            app_name: "App".into(),
            app_pid: 1,
            window_title: "Main".into(),
            display,
            nodes,
            hash: String::new(),
        }
    }

    #[test]
    fn retina_negative_origin_maps_marks_and_draws_badges_accurately() {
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
        let play_bounds = Rect::new(-1240, 350, 80, 40);
        let outside_bounds = Rect::new(-1440, 100, 50, 30);
        let tree = mk_tree(
            display,
            vec![
                mk_node("@e1", UiRole::Button, "Outside", outside_bounds),
                mk_node("@e5", UiRole::Button, "Play", play_bounds),
            ],
        );
        let (w, h) = (2880u32, 1800u32);
        let stride = (w * 4) as usize;
        let bytes = vec![240u8; stride * h as usize];
        let crop = Rect::new(200, 400, 1600, 1000);
        let res = encode_som_overlay(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Rgba,
            crop,
            &tree,
            800,
            95,
            36,
        )
        .unwrap();
        assert!(!res.grid_mode);
        assert_eq!(res.crop_bounds_px, crop);
        assert_eq!(res.encoded_size, [800, 500]);
        assert_eq!(res.marks.len(), 1);
        let m = &res.marks[0];
        assert_eq!(m.id, 1);
        assert_eq!(m.mark_id, "@m1");
        assert_eq!(m.ref_id.as_deref(), Some("@e5"));
        assert_eq!(m.bounds, play_bounds);
        assert_eq!(m.center, Point { x: -1200, y: 370 });

        let legend = render_som_legend(&res.marks);
        assert_eq!(legend, "@m1 (@e5) btn \"Play\" [-1240,350,80,40]");

        let img = image::load_from_memory(&STANDARD.decode(&res.jpeg_b64).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(img.dimensions(), (800, 500));
        let badge_px = img.get_pixel(102, 52).0;
        let bg_px = img.get_pixel(10, 10).0;
        assert!(bg_px[0] > 220 && bg_px[1] > 220 && bg_px[2] > 220);
        assert!(badge_px[0] < 80 && badge_px[1] < 80 && badge_px[2] < 80);
    }

    #[test]
    fn secure_nodes_never_appear_in_marks_or_legend() {
        let mut pw = mk_node(
            "@e1",
            UiRole::TextField,
            "Password",
            Rect::new(40, 40, 200, 32),
        );
        pw.secure = true;
        pw.value = Some("top-secret-passphrase".into());
        let ok = mk_node("@e2", UiRole::Button, "Sign In", Rect::new(40, 90, 100, 32));
        let mut disabled = mk_node("@e3", UiRole::Button, "Disabled", Rect::new(40, 140, 100, 32));
        disabled.enabled = false;
        let zero = mk_node("@e4", UiRole::Button, "Zero", Rect::new(40, 180, 0, 32));
        let tree = mk_tree(
            DisplayInfo::default(),
            vec![pw, ok, disabled, zero],
        );
        let (w, h) = (320u32, 240u32);
        let stride = (w * 4) as usize;
        let bytes = vec![128u8; stride * h as usize];
        let res = encode_som_overlay(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Rgba,
            Rect::new(0, 0, w, h),
            &tree,
            320,
            85,
            36,
        )
        .unwrap();
        assert!(!res.grid_mode);
        assert_eq!(res.marks.len(), 1);
        assert_eq!(res.marks[0].ref_id.as_deref(), Some("@e2"));
        let legend = render_som_legend(&res.marks);
        assert!(!legend.contains("Password"));
        assert!(!legend.contains("top-secret-passphrase"));
        assert!(!serde_json::to_string(&res.marks).unwrap().contains("top-secret-passphrase"));
    }

    #[test]
    fn zero_ax_grid_fallback_covers_crop_display_points_and_renders_legend() {
        let display = DisplayInfo {
            id: 1,
            width_px: 1280,
            height_px: 800,
            width_pt: 1280.0,
            height_pt: 800.0,
            scale_factor: 1.0,
            origin_x: 0,
            origin_y: 0,
        };
        let tree = mk_tree(
            display,
            vec![
                mk_node("@e0", UiRole::Window, "", Rect::new(0, 0, 1280, 800)),
                mk_node("@e1", UiRole::Group, "  ", Rect::new(0, 0, 1280, 800)),
                mk_node("@e2", UiRole::ScrollArea, "", Rect::new(0, 0, 1280, 800)),
            ],
        );
        let (w, h) = (640u32, 400u32);
        let stride = (w * 4) as usize;
        let bytes = vec![200u8; stride * h as usize];
        let res = encode_som_overlay(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Rgba,
            Rect::new(0, 0, w, h),
            &tree,
            640,
            90,
            36,
        )
        .unwrap();
        assert!(res.grid_mode);
        assert_eq!(res.marks.len(), 12);
        assert_eq!(res.marks[0].mark_id, "@m1");
        assert_eq!(res.marks[0].ref_id, None);
        assert_eq!(res.marks[0].role, UiRole::Unknown);
        assert_eq!(res.marks[0].name, "Grid A1");
        assert_eq!(res.marks[0].bounds.x, 0);
        assert_eq!(res.marks[0].bounds.y, 0);
        assert_eq!(res.marks[0].bounds.w, 320);
        assert_eq!(res.marks[11].mark_id, "@m12");
        assert_eq!(res.marks[11].name, "Grid D3");
        assert_eq!(
            res.marks[11].bounds.x + res.marks[11].bounds.w as i32,
            1280
        );
        assert_eq!(
            res.marks[11].bounds.y + res.marks[11].bounds.h as i32,
            800
        );
        assert_eq!(res.marks[11].center, res.marks[11].bounds.center());

        let legend = render_som_legend(&res.marks);
        assert_eq!(legend.lines().count(), 12);
        assert!(legend.lines().next().unwrap().starts_with("@m1 grid \"A1\" [0,0,320,"));

        let img = image::load_from_memory(&STANDARD.decode(&res.jpeg_b64).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(img.dimensions(), (640, 400));
        let mut altered = 0usize;
        for px in img.pixels() {
            if px.0[0].abs_diff(200) > 30 || px.0[1].abs_diff(200) > 30 || px.0[2].abs_diff(200) > 30
            {
                altered += 1;
            }
        }
        assert!(altered > 200);
    }

    #[test]
    fn max_marks_caps_preferring_interactive_and_clamps_edge_pills() {
        let mut nodes = Vec::new();
        nodes.push(mk_node(
            "@t1",
            UiRole::StaticText,
            "Header",
            Rect::new(0, 0, 100, 20),
        ));
        for i in 0..10 {
            nodes.push(mk_node(
                &format!("@b{i}"),
                UiRole::Button,
                &format!("Btn {i}"),
                Rect::new(i * 30, 0, 24, 20),
            ));
        }
        nodes.push(mk_node(
            "@edge",
            UiRole::Button,
            "Corner",
            Rect::new(315, 235, 10, 10),
        ));
        let tree = mk_tree(
            DisplayInfo {
                width_px: 320,
                height_px: 240,
                width_pt: 320.0,
                height_pt: 240.0,
                ..DisplayInfo::default()
            },
            nodes,
        );
        let (w, h) = (320u32, 240u32);
        let stride = (w * 4) as usize;
        let bytes = vec![240u8; stride * h as usize];
        let res = encode_som_overlay(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Rgba,
            Rect::new(0, 0, w, h),
            &tree,
            320,
            90,
            5,
        )
        .unwrap();
        assert_eq!(res.marks.len(), 5);
        assert!(res.marks.iter().all(|m| m.role == UiRole::Button));

        let full = encode_som_overlay(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Rgba,
            Rect::new(0, 0, w, h),
            &tree,
            320,
            90,
            0,
        )
        .unwrap();
        assert_eq!(full.marks.len(), 12);
        assert_eq!(full.marks.last().unwrap().ref_id.as_deref(), Some("@t1"));
        let decoded = image::load_from_memory(&STANDARD.decode(&full.jpeg_b64).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(decoded.dimensions(), (320, 240));
        let img = &decoded;
        let corner_dark = (300..320)
            .flat_map(|x| (220..240).map(move |y| img.get_pixel(x, y).0))
            .any(|p| p[0] < 80 && p[1] < 80 && p[2] < 80);
        assert!(corner_dark);
    }

    #[test]
    fn retina_negative_origin_grid_fallback_and_overlapping_edge_pills() {
        let display = DisplayInfo {
            id: 3,
            width_px: 2880,
            height_px: 1800,
            width_pt: 1440.0,
            height_pt: 900.0,
            scale_factor: 2.0,
            origin_x: -1440,
            origin_y: -900,
        };
        let tree = mk_tree(display.clone(), vec![]);
        let (w, h) = (2880u32, 1800u32);
        let stride = (w * 4) as usize;
        let bytes = vec![60u8; stride * h as usize];
        let crop = Rect::new(200, 400, 1600, 1200);
        let res = encode_som_overlay(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Bgra,
            crop,
            &tree,
            800,
            85,
            36,
        )
        .unwrap();
        assert!(res.grid_mode);
        assert_eq!(res.marks.len(), 12);
        assert_eq!(res.marks[0].bounds, Rect::new(-1340, -700, 200, 200));
        assert_eq!(res.marks[0].center, Point { x: -1240, y: -600 });
        assert_eq!(res.marks[11].bounds, Rect::new(-740, -300, 200, 200));
        assert_eq!(res.marks[11].center, Point { x: -640, y: -200 });

        let round_trip: SomMark =
            serde_json::from_str(&serde_json::to_string(&res.marks[0]).unwrap()).unwrap();
        assert_eq!(round_trip, res.marks[0]);
        assert!(SomOverlayResult::default().marks.is_empty());

        let stacked = mk_tree(
            DisplayInfo {
                width_px: 16,
                height_px: 16,
                width_pt: 16.0,
                height_pt: 16.0,
                ..DisplayInfo::default()
            },
            vec![
                mk_node("@a", UiRole::Button, "A", Rect::new(0, 0, 8, 8)),
                mk_node("@b", UiRole::Button, "B", Rect::new(0, 0, 8, 8)),
            ],
        );
        let tiny_bytes = vec![240u8; 16 * 16 * 4];
        let tiny = encode_som_overlay(
            &tiny_bytes,
            16,
            16,
            64,
            PixelFormat::Rgba,
            Rect::new(0, 0, 16, 16),
            &stacked,
            16,
            90,
            36,
        )
        .unwrap();
        assert_eq!(tiny.marks.len(), 2);
        assert_eq!(tiny.encoded_size, [16, 16]);
    }
}
