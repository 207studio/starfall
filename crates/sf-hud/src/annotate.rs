use serde::{Deserialize, Serialize};
use sf_protocol::{DisplayInfo, Rect};
use std::fmt::Write as _;

pub const REGION_DRAG_THRESHOLD_PX: f32 = 8.0;
pub const CORNER_PANEL_WIDTH_PX: f32 = 320.0;
pub const CORNER_PANEL_EDGE_MARGIN_PX: f32 = 16.0;
pub const COLLISION_MARGIN_PX: f32 = 12.0;
pub const POINT_BADGE_RADIUS_PX: f32 = 13.0;
pub const MAX_MARKS: usize = 200;
pub const MAX_NOTE_CHARS: usize = 2000;
pub const MAX_UNDO_DEPTH: usize = 100;
pub const CARD_PADDING_PX: f32 = 12.0;
pub const CARD_HEADER_HEIGHT_PX: f32 = 32.0;
pub const CARD_SECTION_GAP_PX: f32 = 8.0;
pub const CARD_ROW_HEIGHT_PX: f32 = 40.0;
pub const CARD_ROW_GAP_PX: f32 = 6.0;
pub const CARD_VISIBLE_ROWS: usize = 6;
pub const CARD_SUMMARY_HEIGHT_PX: f32 = 36.0;
pub const CARD_FOOTER_HEIGHT_PX: f32 = 36.0;
pub const FOLDED_PILL_WIDTH_PX: f32 = 244.0;
pub const FOLDED_PILL_HEIGHT_PX: f32 = 48.0;
const COVERAGE_TIE_AREA_PX: f32 = 0.5;

pub fn panel_height(mark_count: usize, folded: bool, confirm_close: bool) -> f32 {
    if folded && !confirm_close {
        return FOLDED_PILL_HEIGHT_PX;
    }
    let rows = mark_count.clamp(1, CARD_VISIBLE_ROWS) as f32;
    let list = rows * CARD_ROW_HEIGHT_PX + (rows - 1.0) * CARD_ROW_GAP_PX;
    CARD_PADDING_PX * 2.0
        + CARD_HEADER_HEIGHT_PX
        + CARD_SECTION_GAP_PX * 3.0
        + list
        + CARD_SUMMARY_HEIGHT_PX
        + CARD_FOOTER_HEIGHT_PX
}

pub fn panel_width(folded: bool, confirm_close: bool) -> f32 {
    if folded && !confirm_close {
        FOLDED_PILL_WIDTH_PX
    } else {
        CORNER_PANEL_WIDTH_PX
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Point,
    Region,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationMark {
    pub id: u32,
    pub kind: AnnotationKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub note: String,
}

impl AnnotationMark {
    pub fn point(id: u32, x: f32, y: f32, note: impl Into<String>) -> Self {
        Self {
            id,
            kind: AnnotationKind::Point,
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
            w: 0.0,
            h: 0.0,
            note: truncate_note(note.into()),
        }
    }

    pub fn region(id: u32, x: f32, y: f32, w: f32, h: f32, note: impl Into<String>) -> Self {
        let x0 = x.min(x + w).clamp(0.0, 1.0);
        let y0 = y.min(y + h).clamp(0.0, 1.0);
        let x1 = x.max(x + w).clamp(0.0, 1.0);
        let y1 = y.max(y + h).clamp(0.0, 1.0);
        Self {
            id,
            kind: AnnotationKind::Region,
            x: x0,
            y: y0,
            w: (x1 - x0).max(0.0),
            h: (y1 - y0).max(0.0),
            note: truncate_note(note.into()),
        }
    }

    pub fn from_pointer_gesture(
        id: u32,
        x0_px: f32,
        y0_px: f32,
        x1_px: f32,
        y1_px: f32,
        stage_w: f32,
        stage_h: f32,
    ) -> Self {
        let safe_w = stage_w.max(1.0);
        let safe_h = stage_h.max(1.0);
        let dx = x1_px - x0_px;
        let dy = y1_px - y0_px;
        if is_region_drag(dx, dy) {
            let rx0 = x0_px.min(x1_px) / safe_w;
            let ry0 = y0_px.min(y1_px) / safe_h;
            let rw = dx.abs() / safe_w;
            let rh = dy.abs() / safe_h;
            Self::region(id, rx0, ry0, rw, rh, "")
        } else {
            Self::point(id, x0_px / safe_w, y0_px / safe_h, "")
        }
    }

    pub fn to_display_rect(&self, display: Rect) -> Rect {
        let dw = display.w as f32;
        let dh = display.h as f32;
        match self.kind {
            AnnotationKind::Point => {
                let px = display.x + (self.x.clamp(0.0, 1.0) * dw).round() as i32;
                let py = display.y + (self.y.clamp(0.0, 1.0) * dh).round() as i32;
                Rect::new(px, py, 0, 0)
            }
            AnnotationKind::Region => {
                let x0 = display.x + (self.x.clamp(0.0, 1.0) * dw).round() as i32;
                let y0 = display.y + (self.y.clamp(0.0, 1.0) * dh).round() as i32;
                let x1 = display.x + ((self.x + self.w).clamp(0.0, 1.0) * dw).round() as i32;
                let y1 = display.y + ((self.y + self.h).clamp(0.0, 1.0) * dh).round() as i32;
                let rw = if display.w == 0 {
                    0
                } else {
                    (x1 - x0).max(1) as u32
                };
                let rh = if display.h == 0 {
                    0
                } else {
                    (y1 - y0).max(1) as u32
                };
                Rect::new(x0, y0, rw, rh)
            }
        }
    }

    fn same_place(&self, other: &Self) -> bool {
        self.kind == other.kind
            && [self.x, self.y, self.w, self.h] == [other.x, other.y, other.w, other.h]
    }

    fn stage_aabb(&self, stage_w: f32, stage_h: f32) -> Aabb {
        match self.kind {
            AnnotationKind::Point => {
                let cx = self.x.clamp(0.0, 1.0) * stage_w;
                let cy = self.y.clamp(0.0, 1.0) * stage_h;
                Aabb {
                    x0: cx - POINT_BADGE_RADIUS_PX,
                    y0: cy - POINT_BADGE_RADIUS_PX,
                    x1: cx + POINT_BADGE_RADIUS_PX,
                    y1: cy + POINT_BADGE_RADIUS_PX,
                }
            }
            AnnotationKind::Region => {
                let x0 = self.x.clamp(0.0, 1.0) * stage_w;
                let y0 = self.y.clamp(0.0, 1.0) * stage_h;
                let x1 = (self.x + self.w).clamp(0.0, 1.0) * stage_w;
                let y1 = (self.y + self.h).clamp(0.0, 1.0) * stage_h;
                Aabb { x0, y0, x1, y1 }
            }
        }
    }
}

pub fn display_logical_rect(info: &DisplayInfo) -> Rect {
    Rect::new(
        info.origin_x,
        info.origin_y,
        info.width_pt.round().max(0.0) as u32,
        info.height_pt.round().max(0.0) as u32,
    )
}

pub fn is_region_drag(dx: f32, dy: f32) -> bool {
    dx.hypot(dy) >= REGION_DRAG_THRESHOLD_PX
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelCorner {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

impl PanelCorner {
    pub const fn as_index(self) -> i32 {
        match self {
            Self::BottomRight => 0,
            Self::BottomLeft => 1,
            Self::TopRight => 2,
            Self::TopLeft => 3,
        }
    }

    pub const fn from_index(index: i32) -> Self {
        match index {
            1 => Self::BottomLeft,
            2 => Self::TopRight,
            3 => Self::TopLeft,
            _ => Self::BottomRight,
        }
    }

    pub const fn initial_for_pointer(pointer_x_norm: f32) -> Self {
        if pointer_x_norm < 0.5 {
            Self::BottomRight
        } else {
            Self::BottomLeft
        }
    }

    pub const fn dodge_order(self) -> [Self; 4] {
        match self {
            Self::BottomRight => [
                Self::BottomRight,
                Self::BottomLeft,
                Self::TopRight,
                Self::TopLeft,
            ],
            Self::BottomLeft => [
                Self::BottomLeft,
                Self::BottomRight,
                Self::TopLeft,
                Self::TopRight,
            ],
            Self::TopRight => [
                Self::TopRight,
                Self::TopLeft,
                Self::BottomRight,
                Self::BottomLeft,
            ],
            Self::TopLeft => [
                Self::TopLeft,
                Self::TopRight,
                Self::BottomLeft,
                Self::BottomRight,
            ],
        }
    }

    fn panel_aabb(self, stage_w: f32, stage_h: f32, panel_w: f32, panel_h: f32) -> Aabb {
        let edge = CORNER_PANEL_EDGE_MARGIN_PX;
        let max_x = (stage_w - panel_w).max(0.0);
        let max_y = (stage_h - panel_h).max(0.0);
        let x0 = match self {
            Self::BottomRight | Self::TopRight => (stage_w - edge - panel_w).clamp(0.0, max_x),
            Self::BottomLeft | Self::TopLeft => edge.min(max_x),
        };
        let y0 = match self {
            Self::BottomRight | Self::BottomLeft => (stage_h - edge - panel_h).clamp(0.0, max_y),
            Self::TopRight | Self::TopLeft => edge.min(max_y),
        };
        Aabb {
            x0,
            y0,
            x1: x0 + panel_w,
            y1: y0 + panel_h,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Aabb {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Aabb {
    fn expand(self, margin: f32) -> Self {
        Self {
            x0: self.x0 - margin,
            y0: self.y0 - margin,
            x1: self.x1 + margin,
            y1: self.y1 + margin,
        }
    }

    fn overlap_area(self, other: Self) -> f32 {
        let width = self.x1.min(other.x1) - self.x0.max(other.x0);
        let height = self.y1.min(other.y1) - self.y0.max(other.y0);
        width.max(0.0) * height.max(0.0)
    }

    fn intersects(self, other: Self) -> bool {
        self.x0 < other.x1 && self.x1 > other.x0 && self.y0 < other.y1 && self.y1 > other.y0
    }
}

fn corner_collides(
    corner: PanelCorner,
    marks: &[AnnotationMark],
    stage_w: f32,
    stage_h: f32,
    panel_w: f32,
    panel_h: f32,
) -> bool {
    let panel = corner
        .panel_aabb(stage_w, stage_h, panel_w, panel_h)
        .expand(COLLISION_MARGIN_PX);
    marks.iter().any(|mark| {
        let mark_box = mark.stage_aabb(stage_w, stage_h).expand(COLLISION_MARGIN_PX);
        panel.intersects(mark_box)
    })
}

fn covered_mark_area(
    corner: PanelCorner,
    marks: &[AnnotationMark],
    stage_w: f32,
    stage_h: f32,
    panel_w: f32,
    panel_h: f32,
) -> f32 {
    let panel = corner.panel_aabb(stage_w, stage_h, panel_w, panel_h);
    marks
        .iter()
        .map(|mark| panel.overlap_area(mark.stage_aabb(stage_w, stage_h)))
        .sum()
}

fn least_covering_corner(
    preferred: PanelCorner,
    marks: &[AnnotationMark],
    stage_w: f32,
    stage_h: f32,
    panel_w: f32,
    panel_h: f32,
) -> PanelCorner {
    let area =
        |corner| covered_mark_area(corner, marks, stage_w, stage_h, panel_w, panel_h);
    preferred
        .dodge_order()
        .into_iter()
        .fold((preferred, area(preferred)), |best, candidate| {
            let covered = area(candidate);
            if covered + COVERAGE_TIE_AREA_PX < best.1 {
                (candidate, covered)
            } else {
                best
            }
        })
        .0
}

pub fn choose_panel_corner(
    pointer_x_norm: f32,
    marks: &[AnnotationMark],
    stage_w: f32,
    stage_h: f32,
    panel_w: f32,
    panel_h: f32,
) -> PanelCorner {
    let initial = PanelCorner::initial_for_pointer(pointer_x_norm);
    for candidate in initial.dodge_order() {
        if !corner_collides(candidate, marks, stage_w, stage_h, panel_w, panel_h) {
            return candidate;
        }
    }
    least_covering_corner(initial, marks, stage_w, stage_h, panel_w, panel_h)
}

pub fn choose_panel_corner_staying(
    current: PanelCorner,
    pointer_x_norm: f32,
    marks: &[AnnotationMark],
    stage_w: f32,
    stage_h: f32,
    panel_w: f32,
    panel_h: f32,
) -> PanelCorner {
    if !corner_collides(current, marks, stage_w, stage_h, panel_w, panel_h) {
        return current;
    }
    let initial = PanelCorner::initial_for_pointer(pointer_x_norm);
    for candidate in initial.dodge_order() {
        if candidate != current
            && !corner_collides(candidate, marks, stage_w, stage_h, panel_w, panel_h)
        {
            return candidate;
        }
    }
    least_covering_corner(current, marks, stage_w, stage_h, panel_w, panel_h)
}

pub fn annotation_has_content(marks: &[AnnotationMark], summary_note: &str) -> bool {
    !marks.is_empty() || !summary_note.trim().is_empty()
}

pub fn format_annotation_prompt(
    marks: &[AnnotationMark],
    summary_note: &str,
    display: Rect,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "[Annotated Screen Context]");
    let _ = writeln!(
        out,
        "Display: ({}, {}) {}x{}",
        display.x, display.y, display.w, display.h
    );
    for (idx, mark) in marks.iter().enumerate() {
        let number = idx + 1;
        let rect = mark.to_display_rect(display);
        let note = mark.note.trim();
        match mark.kind {
            AnnotationKind::Point => {
                if note.is_empty() {
                    let _ = writeln!(out, "#{number} [point @ ({},{})]", rect.x, rect.y);
                } else {
                    let _ = writeln!(out, "#{number} [point @ ({},{})] {note}", rect.x, rect.y);
                }
            }
            AnnotationKind::Region => {
                if note.is_empty() {
                    let _ = writeln!(
                        out,
                        "#{number} [region @ ({},{},{},{})]",
                        rect.x, rect.y, rect.w, rect.h
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "#{number} [region @ ({},{},{},{})] {note}",
                        rect.x, rect.y, rect.w, rect.h
                    );
                }
            }
        }
    }
    let summary = summary_note.trim();
    if !summary.is_empty() {
        let _ = writeln!(out, "Summary: {summary}");
    }
    out.trim_end().to_string()
}

pub fn renumber_marks(marks: &mut [AnnotationMark]) {
    for (idx, mark) in marks.iter_mut().enumerate() {
        mark.id = (idx + 1) as u32;
    }
}

fn truncate_note(raw: String) -> String {
    if raw.chars().count() <= MAX_NOTE_CHARS {
        raw
    } else {
        raw.chars().take(MAX_NOTE_CHARS).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseOutcome {
    CloseNow,
    AskConfirm,
    DismissConfirm,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationSession {
    pub marks: Vec<AnnotationMark>,
    pub undo_stack: Vec<Vec<AnnotationMark>>,
    pub pointer_x_norm: f32,
    pub corner: PanelCorner,
    pub folded: bool,
    pub confirm_close: bool,
    pub summary_note: String,
    pub selected_id: Option<u32>,
    stage_size: Option<(f32, f32)>,
}

impl Default for AnnotationSession {
    fn default() -> Self {
        Self::new(0.25)
    }
}

impl AnnotationSession {
    pub fn new(pointer_x_norm: f32) -> Self {
        let clamped = pointer_x_norm.clamp(0.0, 1.0);
        Self {
            marks: Vec::new(),
            undo_stack: Vec::new(),
            pointer_x_norm: clamped,
            corner: PanelCorner::initial_for_pointer(clamped),
            folded: false,
            confirm_close: false,
            summary_note: String::new(),
            selected_id: None,
            stage_size: None,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn estimated_panel_height(&self) -> f32 {
        panel_height(self.marks.len(), self.folded, self.confirm_close)
    }

    pub fn estimated_panel_width(&self) -> f32 {
        panel_width(self.folded, self.confirm_close)
    }

    pub fn toggle_fold(&mut self) {
        self.folded = !self.folded;
        self.settle_corner();
    }

    fn settle_corner(&mut self) {
        if let Some((stage_w, stage_h)) = self.stage_size {
            let panel_w = self.estimated_panel_width();
            let panel_h = self.estimated_panel_height();
            self.relocate_corner(stage_w, stage_h, panel_w, panel_h);
        }
    }

    fn remember_for_undo(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_DEPTH {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(self.marks.clone());
    }

    pub fn add_mark(
        &mut self,
        mut mark: AnnotationMark,
        stage_w: f32,
        stage_h: f32,
        panel_w: f32,
        panel_h: f32,
    ) -> Option<u32> {
        if self.marks.len() >= MAX_MARKS {
            return None;
        }
        self.remember_for_undo();
        let id = (self.marks.len() + 1) as u32;
        mark.id = id;
        self.marks.push(mark);
        self.confirm_close = false;
        self.selected_id = Some(id);
        self.stage_size = Some((stage_w, stage_h));
        self.relocate_corner(stage_w, stage_h, panel_w, panel_h);
        Some(id)
    }

    pub fn add_pointer_gesture(
        &mut self,
        x0_px: f32,
        y0_px: f32,
        x1_px: f32,
        y1_px: f32,
        stage_w: f32,
        stage_h: f32,
    ) -> Option<u32> {
        let next_id = (self.marks.len() + 1) as u32;
        let mark = AnnotationMark::from_pointer_gesture(
            next_id, x0_px, y0_px, x1_px, y1_px, stage_w, stage_h,
        );
        let panel_w = panel_width(self.folded, false);
        let panel_h = panel_height(self.marks.len() + 1, self.folded, false);
        self.add_mark(mark, stage_w, stage_h, panel_w, panel_h)
    }

    pub fn update_note(&mut self, id: u32, note: impl Into<String>) -> bool {
        let Some(pos) = self.marks.iter().position(|m| m.id == id) else {
            return false;
        };
        let note = truncate_note(note.into());
        let target = self.marks[pos].clone();
        let twins_before = self.marks[..pos]
            .iter()
            .filter(|m| m.same_place(&target))
            .count();
        for snapshot in &mut self.undo_stack {
            if let Some(earlier) = snapshot
                .iter_mut()
                .filter(|m| m.same_place(&target))
                .nth(twins_before)
            {
                earlier.note.clone_from(&note);
            }
        }
        self.marks[pos].note = note;
        true
    }

    pub fn remove_mark(&mut self, id: u32) -> bool {
        let Some(pos) = self.marks.iter().position(|m| m.id == id) else {
            return false;
        };
        self.remember_for_undo();
        self.marks.remove(pos);
        renumber_marks(&mut self.marks);
        if self.marks.is_empty() {
            self.confirm_close = false;
            self.selected_id = None;
        } else {
            self.selected_id = self.selected_id.map(|sel| sel.min(self.marks.len() as u32));
        }
        self.settle_corner();
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.marks = prev;
        renumber_marks(&mut self.marks);
        self.confirm_close = false;
        self.selected_id = self.marks.last().map(|m| m.id);
        self.settle_corner();
        true
    }

    pub fn reorder(&mut self, from_idx: usize, to_idx: usize) -> bool {
        if from_idx >= self.marks.len() || to_idx >= self.marks.len() || from_idx == to_idx {
            return false;
        }
        self.remember_for_undo();
        let item = self.marks.remove(from_idx);
        self.marks.insert(to_idx, item);
        renumber_marks(&mut self.marks);
        self.selected_id = Some((to_idx + 1) as u32);
        true
    }

    pub fn relocate_corner(&mut self, stage_w: f32, stage_h: f32, panel_w: f32, panel_h: f32) {
        self.corner = choose_panel_corner_staying(
            self.corner,
            self.pointer_x_norm,
            &self.marks,
            stage_w,
            stage_h,
            panel_w,
            panel_h,
        );
    }

    pub fn request_close(&mut self) -> CloseOutcome {
        if self.marks.is_empty() {
            CloseOutcome::CloseNow
        } else {
            self.confirm_close = true;
            self.folded = false;
            self.settle_corner();
            CloseOutcome::AskConfirm
        }
    }

    pub fn handle_escape(&mut self) -> CloseOutcome {
        if self.confirm_close {
            self.confirm_close = false;
            CloseOutcome::DismissConfirm
        } else {
            self.request_close()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_corner_is_opposite_pointer_horizontal_half() {
        assert_eq!(
            choose_panel_corner(0.15, &[], 1920.0, 1080.0, 320.0, 240.0),
            PanelCorner::BottomRight
        );
        assert_eq!(
            choose_panel_corner(0.49, &[], 1920.0, 1080.0, 320.0, 240.0),
            PanelCorner::BottomRight
        );
        assert_eq!(
            choose_panel_corner(0.50, &[], 1920.0, 1080.0, 320.0, 240.0),
            PanelCorner::BottomLeft
        );
        assert_eq!(
            choose_panel_corner(0.88, &[], 1920.0, 1080.0, 320.0, 240.0),
            PanelCorner::BottomLeft
        );
    }

    #[test]
    fn auto_dodging_follows_byeolchae_order_and_stays_put_when_all_four_collide() {
        let stage_w = 1920.0;
        let stage_h = 1080.0;
        let panel_w = 320.0;
        let panel_h = 240.0;

        let br_mark = AnnotationMark::point(1, 0.90, 0.90, "br");
        let bl_mark = AnnotationMark::point(2, 0.08, 0.90, "bl");
        let tr_mark = AnnotationMark::point(3, 0.90, 0.10, "tr");
        let tl_mark = AnnotationMark::point(4, 0.08, 0.10, "tl");

        assert_eq!(
            choose_panel_corner(
                0.2,
                std::slice::from_ref(&br_mark),
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::BottomLeft
        );
        assert_eq!(
            choose_panel_corner(
                0.2,
                &[br_mark.clone(), bl_mark.clone()],
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::TopRight
        );
        assert_eq!(
            choose_panel_corner(
                0.2,
                &[br_mark.clone(), bl_mark.clone(), tr_mark.clone()],
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::TopLeft
        );
        assert_eq!(
            choose_panel_corner(
                0.2,
                &[br_mark.clone(), bl_mark.clone(), tr_mark.clone(), tl_mark.clone()],
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::BottomRight
        );

        assert_eq!(
            choose_panel_corner(
                0.8,
                std::slice::from_ref(&bl_mark),
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::BottomRight
        );
        assert_eq!(
            choose_panel_corner(
                0.8,
                &[bl_mark.clone(), br_mark.clone()],
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::TopLeft
        );
        assert_eq!(
            choose_panel_corner(
                0.8,
                &[bl_mark.clone(), br_mark.clone(), tl_mark.clone()],
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::TopRight
        );
        assert_eq!(
            choose_panel_corner(
                0.8,
                &[bl_mark, br_mark, tl_mark, tr_mark],
                stage_w,
                stage_h,
                panel_w,
                panel_h
            ),
            PanelCorner::BottomLeft
        );
    }

    #[test]
    fn collision_respects_12px_expanded_margin() {
        let stage_w = 1000.0;
        let stage_h = 800.0;
        let panel_w = 320.0;
        let panel_h = 200.0;

        let colliding = AnnotationMark::point(1, 0.630, 0.80, "just inside margin");
        assert_eq!(
            choose_panel_corner(0.2, &[colliding], stage_w, stage_h, panel_w, panel_h),
            PanelCorner::BottomLeft
        );

        let clear = AnnotationMark::point(1, 0.620, 0.80, "outside margin");
        assert_eq!(
            choose_panel_corner(0.2, &[clear], stage_w, stage_h, panel_w, panel_h),
            PanelCorner::BottomRight
        );
    }

    #[test]
    fn click_vs_drag_uses_8px_euclidean_threshold() {
        assert!(!is_region_drag(0.0, 0.0));
        assert!(!is_region_drag(7.9, 0.0));
        assert!(!is_region_drag(5.0, 5.0));
        assert!(is_region_drag(8.0, 0.0));
        assert!(is_region_drag(0.0, -8.0));
        assert!(is_region_drag(6.0, 6.0));

        let click_mark =
            AnnotationMark::from_pointer_gesture(1, 100.0, 200.0, 104.0, 204.0, 1000.0, 1000.0);
        assert_eq!(click_mark.kind, AnnotationKind::Point);
        assert!((click_mark.x - 0.1).abs() < 1e-5);
        assert!((click_mark.y - 0.2).abs() < 1e-5);

        let drag_mark =
            AnnotationMark::from_pointer_gesture(2, 300.0, 400.0, 200.0, 250.0, 1000.0, 1000.0);
        assert_eq!(drag_mark.kind, AnnotationKind::Region);
        assert!((drag_mark.x - 0.2).abs() < 1e-5);
        assert!((drag_mark.y - 0.25).abs() < 1e-5);
        assert!((drag_mark.w - 0.1).abs() < 1e-5);
        assert!((drag_mark.h - 0.15).abs() < 1e-5);
    }

    #[test]
    fn delete_undo_and_reorder_renumber_sequentially() {
        let mut session = AnnotationSession::new(0.2);
        session.add_mark(
            AnnotationMark::point(1, 0.2, 0.2, "first"),
            1280.0,
            800.0,
            320.0,
            240.0,
        );
        session.add_mark(
            AnnotationMark::point(2, 0.4, 0.4, "second"),
            1280.0,
            800.0,
            320.0,
            240.0,
        );
        session.add_mark(
            AnnotationMark::region(3, 0.5, 0.2, 0.1, 0.1, "third"),
            1280.0,
            800.0,
            320.0,
            240.0,
        );

        assert!(session.remove_mark(2));
        let ids_and_notes: Vec<(u32, &str)> = session
            .marks
            .iter()
            .map(|m| (m.id, m.note.as_str()))
            .collect();
        assert_eq!(ids_and_notes, vec![(1, "first"), (2, "third")]);

        assert!(session.undo());
        let restored: Vec<(u32, &str)> = session
            .marks
            .iter()
            .map(|m| (m.id, m.note.as_str()))
            .collect();
        assert_eq!(restored, vec![(1, "first"), (2, "second"), (3, "third")]);

        assert!(session.reorder(2, 0));
        let reordered: Vec<(u32, &str)> = session
            .marks
            .iter()
            .map(|m| (m.id, m.note.as_str()))
            .collect();
        assert_eq!(reordered, vec![(1, "third"), (2, "first"), (3, "second")]);

        assert!(session.undo());
        assert_eq!(session.marks[0].note, "first");
    }

    #[test]
    fn escape_guard_confirms_only_when_marks_exist() {
        let mut empty = AnnotationSession::new(0.2);
        assert_eq!(empty.handle_escape(), CloseOutcome::CloseNow);

        let mut populated = AnnotationSession::new(0.2);
        populated.add_mark(
            AnnotationMark::point(1, 0.3, 0.3, "keep"),
            1280.0,
            800.0,
            320.0,
            240.0,
        );
        assert_eq!(populated.handle_escape(), CloseOutcome::AskConfirm);
        assert!(populated.confirm_close);
        assert_eq!(populated.handle_escape(), CloseOutcome::DismissConfirm);
        assert!(!populated.confirm_close);
    }

    #[test]
    fn format_prompt_converts_retina_and_negative_display_origins() {
        let retina_left = DisplayInfo {
            id: 2,
            width_px: 3840,
            height_px: 2160,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale_factor: 2.0,
            origin_x: -1920,
            origin_y: -120,
        };
        let display = display_logical_rect(&retina_left);
        assert_eq!(display, Rect::new(-1920, -120, 1920, 1080));

        let marks = vec![
            AnnotationMark::point(1, 0.5, 0.25, "로그인 버튼 클릭"),
            AnnotationMark::region(2, 0.25, 0.5, 0.5, 0.25, "오류 메시지 영역"),
            AnnotationMark::point(3, 0.0, 1.0, ""),
        ];

        assert_eq!(marks[0].to_display_rect(display), Rect::new(-960, 150, 0, 0));
        assert_eq!(
            marks[1].to_display_rect(display),
            Rect::new(-1440, 420, 960, 270)
        );
        assert_eq!(marks[2].to_display_rect(display), Rect::new(-1920, 960, 0, 0));

        let prompt = format_annotation_prompt(&marks, "빨간 배너부터 확인해줘", display);
        let expected = "\
[Annotated Screen Context]
Display: (-1920, -120) 1920x1080
#1 [point @ (-960,150)] 로그인 버튼 클릭
#2 [region @ (-1440,420,960,270)] 오류 메시지 영역
#3 [point @ (-1920,960)]
Summary: 빨간 배너부터 확인해줘";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn session_stays_put_at_current_corner_when_all_four_collide() {
        let mut session = AnnotationSession::new(0.2);
        assert_eq!(session.corner, PanelCorner::BottomRight);

        session.add_mark(
            AnnotationMark::point(1, 0.90, 0.90, "br"),
            1920.0,
            1080.0,
            320.0,
            240.0,
        );
        assert_eq!(session.corner, PanelCorner::BottomLeft);

        session.add_mark(
            AnnotationMark::point(2, 0.08, 0.10, "tl"),
            1920.0,
            1080.0,
            320.0,
            240.0,
        );
        assert_eq!(session.corner, PanelCorner::BottomLeft);

        session.add_mark(
            AnnotationMark::point(3, 0.08, 0.90, "bl"),
            1920.0,
            1080.0,
            320.0,
            240.0,
        );
        assert_eq!(session.corner, PanelCorner::TopRight);

        session.add_mark(
            AnnotationMark::point(4, 0.90, 0.10, "tr"),
            1920.0,
            1080.0,
            320.0,
            240.0,
        );
        assert_eq!(session.corner, PanelCorner::TopRight);
    }

    const DISPLAYS: [(f32, f32); 3] = [(1920.0, 1080.0), (1440.0, 900.0), (3440.0, 1440.0)];

    fn click(session: &mut AnnotationSession, x: f32, y: f32, stage: (f32, f32)) {
        session.add_pointer_gesture(x, y, x, y, stage.0, stage.1);
    }

    fn card_is_clear(session: &AnnotationSession, stage: (f32, f32)) -> bool {
        !corner_collides(
            session.corner,
            &session.marks,
            stage.0,
            stage.1,
            session.estimated_panel_width(),
            session.estimated_panel_height(),
        )
    }

    #[test]
    fn card_height_follows_rows_folding_and_confirmation() {
        let expected = [192.0, 192.0, 238.0, 284.0, 330.0, 376.0, 422.0, 422.0];
        for (count, height) in expected.into_iter().enumerate() {
            assert_eq!(panel_height(count, false, false), height);
            assert_eq!(panel_height(count, false, true), height);
            assert_eq!(panel_height(count, true, true), height);
            assert_eq!(panel_height(count, true, false), FOLDED_PILL_HEIGHT_PX);
        }
        assert_eq!(panel_height(MAX_MARKS, false, false), 422.0);
    }

    #[test]
    fn dodging_counts_the_row_the_new_mark_adds() {
        for stage in DISPLAYS {
            let mut session = AnnotationSession::new(0.2);
            click(&mut session, 40.0, 40.0, stage);
            let x = stage.0 - 100.0;
            let top_with_one_row = stage.1 - 16.0 - panel_height(1, false, false);
            click(&mut session, x, top_with_one_row - 60.0, stage);
            assert_eq!(session.corner, PanelCorner::BottomLeft, "{stage:?}");
            assert!(card_is_clear(&session, stage));
        }
    }

    #[test]
    fn removing_and_undoing_never_move_a_clear_card() {
        for stage in DISPLAYS {
            let mut session = AnnotationSession::new(0.2);
            click(&mut session, stage.0 - 60.0, stage.1 - 60.0, stage);
            assert_eq!(session.corner, PanelCorner::BottomLeft);
            assert!(session.remove_mark(1));
            assert_eq!(session.corner, PanelCorner::BottomLeft);
            assert!(session.undo());
            assert_eq!(session.corner, PanelCorner::BottomLeft);
            assert!(card_is_clear(&session, stage));
        }
    }

    #[test]
    fn unfolding_over_a_mark_moves_the_card_away() {
        for stage in DISPLAYS {
            let mut session = AnnotationSession::new(0.2);
            session.toggle_fold();
            click(&mut session, stage.0 - 80.0, stage.1 - 150.0, stage);
            assert_eq!(session.corner, PanelCorner::BottomRight);
            session.toggle_fold();
            assert_eq!(session.corner, PanelCorner::BottomLeft, "{stage:?}");
            assert!(card_is_clear(&session, stage));
        }
    }

    #[test]
    fn asking_to_close_unfolds_the_card() {
        let mut session = AnnotationSession::new(0.2);
        click(&mut session, 500.0, 500.0, DISPLAYS[0]);
        session.toggle_fold();
        assert_eq!(session.handle_escape(), CloseOutcome::AskConfirm);
        assert!(!session.folded);
        assert_eq!(session.handle_escape(), CloseOutcome::DismissConfirm);
    }

    #[test]
    fn full_collision_picks_the_least_covering_corner() {
        for (stage_w, stage_h) in DISPLAYS {
            let speck = |x: f32, y: f32| AnnotationMark::point(1, x / stage_w, y / stage_h, "");
            let slab = |x: f32, y: f32| {
                AnnotationMark::region(1, x / stage_w, y / stage_h, 200.0 / stage_w, 150.0 / stage_h, "")
            };
            let marks = [
                slab(stage_w - 250.0, stage_h - 200.0),
                slab(40.0, stage_h - 200.0),
                slab(40.0, 40.0),
                speck(stage_w - 80.0, 80.0),
            ];
            let chosen = choose_panel_corner_staying(
                PanelCorner::BottomRight,
                0.2,
                &marks,
                stage_w,
                stage_h,
                320.0,
                300.0,
            );
            assert_eq!(chosen, PanelCorner::TopRight);
        }
    }

    #[test]
    fn undo_history_is_bounded() {
        let mut session = AnnotationSession::new(0.2);
        for step in 0..MAX_UNDO_DEPTH + 20 {
            click(&mut session, step as f32, 500.0, DISPLAYS[0]);
        }
        assert_eq!(session.undo_stack.len(), MAX_UNDO_DEPTH);
    }

    #[test]
    fn undo_keeps_notes_typed_after_the_snapshot() {
        let mut session = AnnotationSession::new(0.2);
        click(&mut session, 300.0, 300.0, DISPLAYS[0]);
        click(&mut session, 300.0, 300.0, DISPLAYS[0]);
        click(&mut session, 900.0, 300.0, DISPLAYS[0]);
        session.update_note(2, "둘째");
        session.undo();
        let notes: Vec<&str> = session.marks.iter().map(|m| m.note.as_str()).collect();
        assert_eq!(notes, ["", "둘째"]);
    }
}
