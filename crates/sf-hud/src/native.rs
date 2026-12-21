use sf_protocol::{Point, Rect};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{LogicalPosition, Window};
use winit::window::{WindowAttributes, WindowLevel};

const OUTSIDE_EVERY_ITEM: LogicalPosition = LogicalPosition::new(-10_000.0, -10_000.0);

pub fn install_backend() -> anyhow::Result<()> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(floating_attributes)
        .select()
        .map_err(|err| anyhow::anyhow!("failed to select Slint winit backend: {err}"))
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
    let mut grip = window
        .with_winit_window(platform::DragGrip::take)
        .flatten();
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

#[cfg(not(target_os = "macos"))]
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

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSColor, NSEvent, NSFloatingWindowLevel, NSStatusWindowLevel, NSView, NSWindow,
        NSWindowCollectionBehavior,
    };
    use sf_protocol::Rect;
    use slint::winit_030::winit;
    use std::ffi::c_void;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const ABOVE_MENU_BAR_AND_DOCK_LEVEL: isize = NSStatusWindowLevel + 1;
    const FROSTED_BLUR_RADIUS: i64 = 80;
    const IMPERCEPTIBLE_BLUR_RADIUS: i64 = 1;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSMainConnectionID() -> *mut c_void;
        fn CGSSetWindowBackgroundBlurRadius(
            connection: *mut c_void,
            window_number: isize,
            radius: i64,
        ) -> i32;
    }

    fn set_blur_radius(ns: &NSWindow, radius: i64) {
        unsafe {
            CGSSetWindowBackgroundBlurRadius(CGSMainConnectionID(), ns.windowNumber(), radius);
        }
    }

    fn ns_window(native: &winit::window::Window) -> Option<Retained<NSWindow>> {
        let RawWindowHandle::AppKit(handle) = native.window_handle().ok()?.as_raw() else {
            return None;
        };
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        view.window()
    }

    pub fn primary_button_is_down() -> bool {
        NSEvent::pressedMouseButtons() & 1 == 1
    }

    pub struct DragGrip {
        horizontal: f64,
        vertical: f64,
    }

    impl DragGrip {
        pub fn take(native: &winit::window::Window) -> Option<Self> {
            let origin = ns_window(native)?.frame().origin;
            let cursor = NSEvent::mouseLocation();
            Some(Self {
                horizontal: cursor.x - origin.x,
                vertical: cursor.y - origin.y,
            })
        }

        pub fn follow_cursor(&self, native: &winit::window::Window) {
            if let Some(ns) = ns_window(native) {
                let mut origin = NSEvent::mouseLocation();
                origin.x -= self.horizontal;
                origin.y -= self.vertical;
                ns.setFrameOrigin(origin);
            }
        }
    }

    fn follow_every_space(ns: &NSWindow) {
        ns.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    }

    pub fn adopt_floating_personality(native: &winit::window::Window) {
        native.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
        let Some(ns) = ns_window(native) else {
            return;
        };
        set_blur_radius(&ns, FROSTED_BLUR_RADIUS);
        ns.setOpaque(false);
        ns.setBackgroundColor(Some(&NSColor::clearColor()));
        ns.setHasShadow(true);
        ns.setMovableByWindowBackground(false);
        ns.setLevel(NSFloatingWindowLevel);
        follow_every_space(&ns);
    }

    pub fn cover(native: &winit::window::Window, display: Rect) {
        let Some(ns) = ns_window(native) else {
            return;
        };
        set_blur_radius(&ns, IMPERCEPTIBLE_BLUR_RADIUS);
        ns.setHasShadow(false);
        ns.setLevel(ABOVE_MENU_BAR_AND_DOCK_LEVEL);
        follow_every_space(&ns);
        native.set_outer_position(winit::dpi::LogicalPosition::new(display.x, display.y));
        let mut frame = ns.frame();
        frame.origin.y += frame.size.height - f64::from(display.h);
        frame.size.width = f64::from(display.w);
        frame.size.height = f64::from(display.h);
        ns.setFrame_display(frame, true);
    }

    pub fn is_veiled(native: &winit::window::Window) -> bool {
        ns_window(native).is_some_and(|ns| ns.alphaValue() < 0.5)
    }

    pub fn apply_veil(native: &winit::window::Window, veiled: bool) {
        if let Some(ns) = ns_window(native) {
            ns.setAlphaValue(if veiled { 0.0 } else { 1.0 });
        }
    }

    pub fn invalidate_shadow(native: &winit::window::Window) {
        if let Some(ns) = ns_window(native) {
            ns.invalidateShadow();
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use sf_protocol::Rect;
    use slint::winit_030::winit;
    use winit::monitor::MonitorHandle;
    use winit::window::{Fullscreen, WindowLevel};

    pub fn adopt_floating_personality(native: &winit::window::Window) {
        native.set_fullscreen(None);
        native.set_window_level(WindowLevel::AlwaysOnTop);
    }

    pub fn cover(native: &winit::window::Window, display: Rect) {
        let monitor = native
            .available_monitors()
            .min_by_key(|monitor| mismatch(monitor, display));
        native.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
    }

    fn mismatch(monitor: &MonitorHandle, display: Rect) -> u64 {
        let position = monitor.position();
        let size = monitor.size();
        [1.0, monitor.scale_factor()]
            .into_iter()
            .map(|scale| {
                let distance = |native: f64, wanted: f64| (native / scale - wanted).abs() as u64;
                distance(position.x.into(), display.x.into())
                    + distance(position.y.into(), display.y.into())
                    + distance(size.width.into(), display.w.into())
                    + distance(size.height.into(), display.h.into())
            })
            .min()
            .unwrap_or(u64::MAX)
    }

    pub fn is_veiled(native: &winit::window::Window) -> bool {
        native.is_visible() == Some(false)
    }

    pub fn apply_veil(native: &winit::window::Window, veiled: bool) {
        native.set_visible(!veiled);
    }

    pub fn invalidate_shadow(_native: &winit::window::Window) {}
}
