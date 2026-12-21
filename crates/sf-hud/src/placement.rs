use sf_protocol::{Point, Rect};

pub const BAR_WIDTH_PT: u32 = 560;
pub const BAR_HEIGHT_PT: u32 = 56;
pub const STACK_GAP_PT: u32 = 8;
pub const MIN_STACK_HEIGHT_PT: u32 = 200;
pub const SCREEN_TOP_INSET_PT: i32 = 40;
pub const SCREEN_EDGE_MARGIN_PT: i32 = 12;
const GRABBABLE_WIDTH_PT: i32 = 48;
const GRABBABLE_HEIGHT_PT: i32 = 24;
pub const POINT_CLEARANCE_PT: i32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Park {
    home: Point,
    spot: Point,
}

impl Park {
    pub fn moving(previous: Option<Park>, anchor: Point, spot: Point) -> Self {
        let home = previous.map_or(anchor, |park| park.resting_place(anchor));
        Self { home, spot }
    }

    pub fn resting_place(self, anchor: Point) -> Point {
        if anchor == self.spot {
            self.home
        } else {
            anchor
        }
    }
}

pub fn parking_spot(display: Rect, window: Rect, points: &[Point]) -> Option<Point> {
    if covered(window, points) == 0 {
        return None;
    }
    let margin = SCREEN_EDGE_MARGIN_PT;
    let left = display.x.saturating_add(margin);
    let right = right_edge(display.x, display.w)
        .saturating_sub(margin)
        .saturating_sub_unsigned(window.w)
        .max(left);
    let top = display.y.saturating_add(SCREEN_TOP_INSET_PT);
    let bottom = right_edge(display.y, display.h)
        .saturating_sub(margin)
        .saturating_sub_unsigned(window.h)
        .max(top);
    let beyond = POINT_CLEARANCE_PT + 1;
    let mut columns = vec![
        window.x,
        display.center().x - window.w as i32 / 2,
        left,
        right,
    ];
    let mut rows = vec![window.y, top, bottom, top + (bottom - top) / 2];
    for point in points {
        columns.push(point.x.saturating_add(beyond));
        columns.push(
            point
                .x
                .saturating_sub(POINT_CLEARANCE_PT)
                .saturating_sub_unsigned(window.w),
        );
        rows.push(point.y.saturating_add(beyond));
        rows.push(
            point
                .y
                .saturating_sub(POINT_CLEARANCE_PT)
                .saturating_sub_unsigned(window.h),
        );
    }
    for x in &mut columns {
        *x = (*x).clamp(left, right);
    }
    for y in &mut rows {
        *y = (*y).clamp(top, bottom);
    }
    columns
        .iter()
        .flat_map(|&x| rows.iter().map(move |&y| Point { x, y }))
        .min_by_key(|spot| {
            let moved = Rect::new(spot.x, spot.y, window.w, window.h);
            let travel = u64::from(spot.x.abs_diff(window.x)).pow(2)
                + u64::from(spot.y.abs_diff(window.y)).pow(2);
            (covered(moved, points), travel)
        })
        .filter(|spot| {
            *spot
                != Point {
                    x: window.x,
                    y: window.y,
                }
        })
}

fn covered(window: Rect, points: &[Point]) -> usize {
    let reaches = |start: i32, length: u32, value: i32| {
        value >= start.saturating_sub(POINT_CLEARANCE_PT)
            && value < right_edge(start, length).saturating_add(POINT_CLEARANCE_PT)
    };
    points
        .iter()
        .filter(|point| {
            reaches(window.x, window.w, point.x) && reaches(window.y, window.h, point.y)
        })
        .count()
}

pub fn scale_point(point: Point, factor: f64) -> Point {
    let scaled = |value: i32| (f64::from(value) * factor).round() as i32;
    Point {
        x: scaled(point.x),
        y: scaled(point.y),
    }
}

pub fn scale_rect(rect: Rect, factor: f64) -> Rect {
    let origin = scale_point(
        Point {
            x: rect.x,
            y: rect.y,
        },
        factor,
    );
    let scaled = |value: u32| (f64::from(value) * factor).round() as u32;
    Rect::new(origin.x, origin.y, scaled(rect.w), scaled(rect.h))
}

pub fn card_origin(display: Rect, card_height: u32) -> Point {
    let centred = display.center().y - (card_height / 2) as i32;
    Point {
        x: display.center().x - BAR_WIDTH_PT as i32 / 2,
        y: centred.max(display.y.saturating_add(SCREEN_TOP_INSET_PT)),
    }
}

pub fn card_aside_origin(display: Rect, card_height: u32) -> Point {
    Point {
        x: display.x.saturating_add(SCREEN_EDGE_MARGIN_PT),
        ..card_origin(display, card_height)
    }
}

pub fn glide_point(from: Point, to: Point, progress: f32) -> Point {
    let eased = 1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3);
    let step = |a: i32, b: i32| a + ((b - a) as f32 * eased).round() as i32;
    Point {
        x: step(from.x, to.x),
        y: step(from.y, to.y),
    }
}

pub fn default_bar_origin(display: Rect) -> Point {
    Point {
        x: display.center().x - BAR_WIDTH_PT as i32 / 2,
        y: display.y + SCREEN_TOP_INSET_PT,
    }
}

pub fn stack_max_height(display: Rect, confirm_height: u32) -> u32 {
    let reserved = SCREEN_TOP_INSET_PT.unsigned_abs()
        + SCREEN_EDGE_MARGIN_PT.unsigned_abs()
        + BAR_HEIGHT_PT
        + STACK_GAP_PT
        + confirm_height;
    (display.h * 3 / 5)
        .min(display.h.saturating_sub(reserved))
        .max(MIN_STACK_HEIGHT_PT)
}

pub fn lifted_origin(display: Rect, anchor: Point, window_height: u32) -> Point {
    Point {
        x: reachable_x(display, anchor.x),
        y: lifted_y(display, anchor.y, window_height),
    }
}

fn reachable_x(display: Rect, x: i32) -> i32 {
    let leftmost = right_edge(display.x, 0) - (BAR_WIDTH_PT as i32 - GRABBABLE_WIDTH_PT);
    let rightmost = right_edge(display.x, display.w) - GRABBABLE_WIDTH_PT;
    x.min(rightmost).max(leftmost)
}

fn lifted_y(display: Rect, anchor_y: i32, window_height: u32) -> i32 {
    let highest_reachable = display.y - (BAR_HEIGHT_PT as i32 - GRABBABLE_HEIGHT_PT);
    let inset_top = display.y.saturating_add(SCREEN_TOP_INSET_PT);
    if anchor_y < highest_reachable {
        return inset_top;
    }
    let lowest_top = right_edge(display.y, display.h)
        .saturating_sub(SCREEN_EDGE_MARGIN_PT)
        .saturating_sub_unsigned(window_height);
    if anchor_y <= lowest_top {
        anchor_y
    } else {
        lowest_top.max(anchor_y.min(inset_top))
    }
}

fn right_edge(start: i32, length: u32) -> i32 {
    start.saturating_add_unsigned(length)
}

pub fn display_for_bar(displays: &[Rect], bar: Rect) -> Option<usize> {
    let overlapping = displays
        .iter()
        .enumerate()
        .map(|(index, display)| (index, overlap_area(*display, bar)))
        .filter(|(_, area)| *area > 0)
        .max_by_key(|(_, area)| *area)
        .map(|(index, _)| index);
    overlapping.or_else(|| nearest_display(displays, bar.center()))
}

fn nearest_display(displays: &[Rect], point: Point) -> Option<usize> {
    displays
        .iter()
        .enumerate()
        .min_by_key(|(_, display)| squared_distance(**display, point))
        .map(|(index, _)| index)
}

fn overlap_area(a: Rect, b: Rect) -> u64 {
    let span = |a_start: i32, a_length: u32, b_start: i32, b_length: u32| {
        let end = right_edge(a_start, a_length).min(right_edge(b_start, b_length));
        u64::try_from(i64::from(end) - i64::from(a_start.max(b_start))).unwrap_or(0)
    };
    span(a.x, a.w, b.x, b.w) * span(a.y, a.h, b.y, b.h)
}

fn squared_distance(display: Rect, point: Point) -> u128 {
    let gap = |start: i32, length: u32, value: i32| {
        let nearest = value.clamp(start, right_edge(start, length));
        u128::from(nearest.abs_diff(value))
    };
    let dx = gap(display.x, display.w, point.x);
    let dy = gap(display.y, display.h, point.y);
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Rect = Rect::new(0, 0, 1920, 1080);
    const LEFT: Rect = Rect::new(-1440, -200, 1440, 900);

    const fn at(x: i32, y: i32) -> Point {
        Point { x, y }
    }

    const fn bar_at(x: i32, y: i32) -> Rect {
        Rect::new(x, y, BAR_WIDTH_PT, BAR_HEIGHT_PT)
    }

    #[test]
    fn the_bar_stays_centred_on_a_physical_pixel_desktop_at_every_scale() {
        for factor in [1.0, 1.25, 1.5, 2.0] {
            let physical = Rect::new(-2560, 0, 2560, 1440);
            let logical = scale_rect(physical, 1.0 / factor);
            let origin = scale_point(default_bar_origin(logical), factor);
            let bar_width = f64::from(BAR_WIDTH_PT) * factor;
            let centre = f64::from(origin.x) + bar_width / 2.0;
            assert!((centre + 1280.0).abs() <= 2.0, "{factor}: {centre}");
        }
    }

    #[test]
    fn default_origin_is_centred_below_the_top_inset() {
        assert_eq!(default_bar_origin(MAIN), at(680, 40));
        assert_eq!(default_bar_origin(LEFT), at(-1000, -160));
    }

    #[test]
    fn stack_height_is_a_share_of_the_display_with_a_floor() {
        assert_eq!(stack_max_height(MAIN, 0), 648);
        assert_eq!(stack_max_height(MAIN, 400), 564);
        assert_eq!(stack_max_height(Rect::new(0, 0, 400, 100), 0), 200);
    }

    #[test]
    fn anchor_is_unchanged_when_there_is_room() {
        assert_eq!(lifted_origin(MAIN, at(100, 200), 400), at(100, 200));
        assert_eq!(lifted_origin(MAIN, at(100, 668), 400), at(100, 668));
        assert_eq!(lifted_origin(LEFT, at(-900, -100), 500), at(-900, -100));
    }

    #[test]
    fn window_lifts_just_enough_to_fit() {
        assert_eq!(lifted_origin(MAIN, at(100, 900), 400), at(100, 668));
        assert_eq!(lifted_origin(LEFT, at(-900, 600), 400), at(-900, 288));
    }

    #[test]
    fn lift_stops_at_the_top_inset() {
        assert_eq!(lifted_origin(MAIN, at(100, 500), 2000), at(100, 40));
        assert_eq!(lifted_origin(LEFT, at(-900, 500), 2000), at(-900, -160));
    }

    #[test]
    fn anchor_above_the_inset_is_never_pushed_around() {
        assert_eq!(lifted_origin(MAIN, at(100, 10), 2000), at(100, 10));
        assert_eq!(lifted_origin(MAIN, at(100, 10), 200), at(100, 10));
    }

    #[test]
    fn far_outside_anchor_stays_grabbable() {
        assert_eq!(lifted_origin(MAIN, at(9000, 100), 56), at(1872, 100));
        assert_eq!(lifted_origin(MAIN, at(-9000, 100), 56), at(-512, 100));
        assert_eq!(lifted_origin(MAIN, at(100, -9000), 56), at(100, 40));
        assert_eq!(lifted_origin(MAIN, at(100, 9000), 56), at(100, 1012));
    }

    #[test]
    fn no_displays_means_no_choice() {
        assert_eq!(display_for_bar(&[], bar_at(0, 0)), None);
    }

    #[test]
    fn greatest_overlap_wins() {
        let displays = [MAIN, LEFT];
        assert_eq!(display_for_bar(&displays, bar_at(-100, 100)), Some(0));
        assert_eq!(display_for_bar(&displays, bar_at(-500, 100)), Some(1));
    }

    #[test]
    fn off_screen_bar_goes_to_the_nearest_display() {
        let displays = [MAIN, LEFT];
        assert_eq!(display_for_bar(&displays, bar_at(5000, 100)), Some(0));
        assert_eq!(display_for_bar(&displays, bar_at(-5000, 100)), Some(1));
    }

    fn assert_clears(display: Rect, window: Rect, points: &[Point]) -> Rect {
        let spot = parking_spot(display, window, points).expect("a covered bar must move");
        let moved = Rect::new(spot.x, spot.y, window.w, window.h);
        for point in points {
            assert!(!moved.contains(*point), "{moved:?} still covers {point:?}");
        }
        assert!(moved.x >= display.x && moved.y >= display.y, "{moved:?}");
        assert!(
            right_edge(moved.x, moved.w) <= right_edge(display.x, display.w)
                && right_edge(moved.y, moved.h) <= right_edge(display.y, display.h),
            "{moved:?} left {display:?}"
        );
        moved
    }

    #[test]
    fn a_bar_that_is_not_in_the_way_stays_put() {
        let bar = bar_at(680, 40);
        for points in [
            &[][..],
            &[at(100, 500)],
            &[at(680 - POINT_CLEARANCE_PT - 1, 60)],
            &[at(900, 40 + 56 + POINT_CLEARANCE_PT)],
            &[at(-900, 60), at(100, 900)],
        ] {
            assert_eq!(parking_spot(MAIN, bar, points), None, "{points:?}");
        }
    }

    #[test]
    fn a_covered_point_sends_the_bar_to_the_closest_clear_spot() {
        let moved = assert_clears(MAIN, bar_at(680, 40), &[at(960, 60)]);
        assert_eq!(moved, bar_at(680, 60 + POINT_CLEARANCE_PT + 1));
        assert!(parking_spot(MAIN, bar_at(680, 40), &[at(670, 30)]).is_some());
    }

    #[test]
    fn every_edge_and_corner_of_every_display_can_be_cleared() {
        for display in [MAIN, LEFT] {
            let right = right_edge(display.x, display.w) - 1;
            let bottom = right_edge(display.y, display.h) - 1;
            let centre = display.center();
            for point in [
                at(display.x, display.y),
                at(right, display.y),
                at(display.x, bottom),
                at(right, bottom),
                at(centre.x, display.y),
                at(centre.x, bottom),
                at(display.x, centre.y),
                at(right, centre.y),
                centre,
            ] {
                let spot = lifted_origin(
                    display,
                    at(point.x - BAR_WIDTH_PT as i32 / 2, point.y - 20),
                    BAR_HEIGHT_PT,
                );
                let window = bar_at(spot.x, spot.y);
                if window.contains(point) {
                    assert_clears(display, window, &[point]);
                }
            }
        }
    }

    #[test]
    fn a_drag_keeps_both_of_its_ends_uncovered() {
        assert_clears(MAIN, bar_at(680, 40), &[at(700, 60), at(960, 1040)]);
        assert_clears(MAIN, bar_at(680, 1012), &[at(960, 1030), at(960, 60)]);
        assert_clears(LEFT, bar_at(-1000, -160), &[at(-900, -140), at(-900, 660)]);
    }

    #[test]
    fn a_tall_window_moves_sideways() {
        let tall = Rect::new(680, 40, BAR_WIDTH_PT, 900);
        let moved = assert_clears(MAIN, tall, &[at(960, 500)]);
        assert_ne!(moved.x, tall.x);
    }

    #[test]
    fn a_parked_bar_goes_home_unless_the_user_moved_it() {
        let first = Park::moving(None, at(680, 40), at(680, 85));
        assert_eq!(first.resting_place(at(680, 85)), at(680, 40));
        assert_eq!(first.resting_place(at(100, 500)), at(100, 500));

        let parked_again = Park::moving(Some(first), at(680, 85), at(12, 40));
        assert_eq!(parked_again.resting_place(at(12, 40)), at(680, 40));

        let after_drag = Park::moving(Some(first), at(100, 500), at(100, 40));
        assert_eq!(after_drag.resting_place(at(100, 40)), at(100, 500));
    }

    #[test]
    fn a_window_that_cannot_clear_everything_covers_as_little_as_possible() {
        let display = Rect::new(0, 0, 600, 400);
        let window = Rect::new(20, 40, BAR_WIDTH_PT, 340);
        let spot = parking_spot(display, window, &[at(300, 50), at(300, 100), at(300, 390)]);
        if let Some(spot) = spot {
            let moved = Rect::new(spot.x, spot.y, window.w, window.h);
            assert!(covered(moved, &[at(300, 50), at(300, 100), at(300, 390)]) <= 2);
        }
    }

    #[test]
    fn the_setup_card_is_centred_and_steps_aside_to_the_left() {
        assert_eq!(card_origin(MAIN, 640), at(680, 220));
        assert_eq!(card_origin(MAIN, 2000), at(680, 40));
        assert_eq!(card_aside_origin(LEFT, 640), at(-1428, -70));
    }

    #[test]
    fn a_glide_starts_and_ends_exactly_on_its_points() {
        assert_eq!(glide_point(at(0, 0), at(100, -100), 0.0), at(0, 0));
        assert_eq!(glide_point(at(0, 0), at(100, -100), 2.0), at(100, -100));
        assert!(glide_point(at(0, 0), at(100, -100), 0.5).x > 50);
    }
}
