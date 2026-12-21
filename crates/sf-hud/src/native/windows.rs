use sf_protocol::Rect;
use slint::winit_030::winit;
use winit::platform::windows::{CornerPreference, WindowExtWindows};
use winit::window::{Fullscreen, WindowLevel};

pub fn adopt_floating_personality(native: &winit::window::Window) {
    let requested = native
        .fullscreen()
        .and_then(|_| native.outer_position().ok());
    native.set_fullscreen(None);
    if let Some(position) = requested {
        native.set_outer_position(position);
    }
    native.set_window_level(WindowLevel::AlwaysOnTop);
    native.set_skip_taskbar(true);
    native.set_border_color(None);
    native.set_corner_preference(CornerPreference::DoNotRound);
}

pub fn cover(native: &winit::window::Window, display: Rect) {
    let monitor = native.available_monitors().min_by_key(|monitor| {
        let position = monitor.position();
        let size = monitor.size();
        mismatch(
            Rect::new(position.x, position.y, size.width, size.height),
            display,
        )
    });
    native.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
}

fn mismatch(monitor: Rect, display: Rect) -> u64 {
    [
        monitor.x.abs_diff(display.x),
        monitor.y.abs_diff(display.y),
        monitor.w.abs_diff(display.w),
        monitor.h.abs_diff(display.h),
    ]
    .into_iter()
    .map(u64::from)
    .sum()
}

pub fn is_veiled(native: &winit::window::Window) -> bool {
    native.is_visible() == Some(false)
}

pub fn apply_veil(native: &winit::window::Window, veiled: bool) {
    native.set_visible(!veiled);
    if !veiled {
        native.set_skip_taskbar(true);
    }
}

pub fn desktop_scale(native: &winit::window::Window) -> f64 {
    native.scale_factor()
}

pub fn invalidate_shadow(_native: &winit::window::Window) {}

pub fn begin_app_bundle_drag(_native: &winit::window::Window) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_monitor_under_the_display_wins_even_left_of_the_primary() {
        let monitors = [
            Rect::new(0, 0, 3840, 2160),
            Rect::new(-1920, 0, 1920, 1080),
            Rect::new(3840, 0, 1920, 1080),
        ];
        for display in monitors {
            assert_eq!(
                monitors
                    .into_iter()
                    .min_by_key(|&monitor| mismatch(monitor, display)),
                Some(display)
            );
        }
    }
}
