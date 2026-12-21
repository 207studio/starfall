use sf_protocol::{Point, Rect};

pub const BAR_WIDTH_PT: u32 = 560;
pub const BAR_HEIGHT_PT: u32 = 56;
pub const STACK_GAP_PT: u32 = 8;
pub const MIN_STACK_HEIGHT_PT: u32 = 200;
pub const SCREEN_TOP_INSET_PT: i32 = 40;
pub const SCREEN_EDGE_MARGIN_PT: i32 = 12;
const GRABBABLE_WIDTH_PT: i32 = 48;
const GRABBABLE_HEIGHT_PT: i32 = 24;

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
}
