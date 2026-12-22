use sf_protocol::{Point, Rect};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{LogicalPosition, Window};
use std::ffi::OsStr;
use winit::window::{WindowAttributes, WindowLevel};

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[path = "linux.rs"]
mod platform;

const OUTSIDE_EVERY_ITEM: LogicalPosition = LogicalPosition::new(-10_000.0, -10_000.0);

pub fn install_backend() -> anyhow::Result<()> {
    let mut selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(floating_attributes);
    let chosen = std::env::var_os("SLINT_BACKEND");
    if let Some(renderer) = fallback_renderer(chosen.as_deref(), opengl_available) {
        selector = selector.renderer_name(renderer.into());
    }
    selector
        .select()
        .map_err(|err| anyhow::anyhow!("failed to select Slint winit backend: {err}"))
}

fn fallback_renderer(
    chosen: Option<&OsStr>,
    opengl_available: impl FnOnce() -> bool,
) -> Option<&'static str> {
    let decided = chosen.is_some_and(|choice| !choice.is_empty()) || opengl_available();
    (!decided).then_some("software")
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use platform::opengl_available;

#[cfg(any(target_os = "macos", target_os = "windows"))]
const fn opengl_available() -> bool {
    true
}

fn floating_attributes(attributes: WindowAttributes) -> WindowAttributes {
    attributes
        .with_transparent(true)
        .with_decorations(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_blur(supports_blur())
}

pub const fn supports_blur() -> bool {
    cfg!(target_os = "macos")
}

pub fn show_floating(window: &Window, origin: Point) {
    move_floating(window, origin);
    if window
        .with_winit_window(platform::adopt_floating_personality)
        .is_none()
    {
        adopt_floating_personality_once_mapped(window);
    }
}

fn adopt_floating_personality_once_mapped(window: &Window) {
    let mut adoption_pending = true;
    window.on_winit_window_event(move |slint_window, _| {
        if adoption_pending {
            adoption_pending = slint_window
                .with_winit_window(platform::adopt_floating_personality)
                .is_none();
        }
        EventResult::Propagate
    });
}

pub fn move_floating(window: &Window, origin: Point) {
    window.set_position(LogicalPosition::new(origin.x as f32, origin.y as f32));
}

pub fn cover_display(window: &Window, display: Rect) {
    window.with_winit_window(|native| {
        platform::cover(native, display);
        native.focus_window();
    });
}

#[cfg(target_os = "macos")]
pub fn begin_drag(window: &Window) {
    let mut grip = window.with_winit_window(platform::DragGrip::take).flatten();
    window.on_winit_window_event(move |slint_window, event| {
        let Some(held) = grip.as_ref() else {
            return EventResult::Propagate;
        };
        match event {
            winit::event::WindowEvent::CursorMoved { .. } if platform::primary_button_is_down() => {
                slint_window.with_winit_window(|native| held.follow_cursor(native));
                EventResult::PreventDefault
            }
            winit::event::WindowEvent::MouseInput {
                state: winit::event::ElementState::Released,
                ..
            } => {
                grip = None;
                EventResult::Propagate
            }
            winit::event::WindowEvent::CursorMoved { .. }
            | winit::event::WindowEvent::MouseInput { .. } => {
                grip = None;
                release_pointer_outside(slint_window);
                EventResult::Propagate
            }
            _ => EventResult::Propagate,
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn begin_drag(window: &Window) {
    let drag_started = window.with_winit_window(|native| {
        let started = native.drag_window().is_ok();
        if started {
            native.request_redraw();
        }
        started
    });
    if drag_started == Some(true) {
        release_pointer_on_next_event(window);
    }
}

fn release_pointer_on_next_event(window: &Window) {
    let mut release_pending = true;
    window.on_winit_window_event(move |slint_window, _| {
        if std::mem::take(&mut release_pending) {
            release_pointer_outside(slint_window);
        }
        EventResult::Propagate
    });
}

fn release_pointer_outside(window: &Window) {
    window.dispatch_event(WindowEvent::PointerReleased {
        position: OUTSIDE_EVERY_ITEM,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerExited);
}

pub fn set_veiled(window: &Window, veiled: bool) {
    window.with_winit_window(|native| {
        let was_veiled = platform::is_veiled(native);
        platform::apply_veil(native, veiled);
        if was_veiled && !veiled {
            native.focus_window();
        }
    });
}

pub fn set_ghosted(window: &Window, ghosted: bool) {
    window.with_winit_window(|native| platform::apply_veil(native, ghosted));
}

#[cfg(target_os = "macos")]
pub use platform::activate_app;

#[cfg(not(target_os = "macos"))]
pub fn activate_app(_pid: u32) -> bool {
    false
}

pub fn refresh_shadow(window: &Window) {
    window.with_winit_window(platform::invalidate_shadow);
}

pub fn frame(window: &Window) -> Option<Rect> {
    window
        .with_winit_window(|native| {
            let scale = native.scale_factor();
            let origin = native.outer_position().ok()?.to_logical::<f64>(scale);
            let size = native.outer_size().to_logical::<f64>(scale);
            Some(Rect::new(
                origin.x.round() as i32,
                origin.y.round() as i32,
                size.width.round() as u32,
                size.height.round() as u32,
            ))
        })
        .flatten()
}

pub fn desktop_scale(window: &Window) -> f64 {
    window
        .with_winit_window(platform::desktop_scale)
        .unwrap_or(1.0)
}

pub fn set_click_through(window: &Window, click_through: bool) {
    window.with_winit_window(|native| {
        let _ = native.set_cursor_hittest(!click_through);
    });
}

pub fn set_capture_hidden(window: &Window, hidden: bool) {
    window.with_winit_window(|native| native.set_content_protected(hidden));
}

pub fn begin_app_bundle_drag(window: &Window) -> bool {
    let started = window
        .with_winit_window(platform::begin_app_bundle_drag)
        .unwrap_or(false);
    if started {
        release_pointer_on_next_event(window);
    }
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_rendering_only_steps_in_when_opengl_is_unusable() {
        let pick = |chosen: Option<&str>, usable| {
            fallback_renderer(chosen.map(OsStr::new), move || usable)
        };
        assert_eq!(pick(None, false), Some("software"));
        assert_eq!(pick(Some(""), false), Some("software"));
        assert_eq!(pick(None, true), None);
        assert_eq!(pick(Some("winit-femtovg"), false), None);
    }
}
