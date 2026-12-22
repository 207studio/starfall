use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSColor, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession,
    NSDraggingSource, NSEvent, NSEventType, NSFloatingWindowLevel, NSStatusWindowLevel, NSView,
    NSWindow, NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString, NSURL};
use sf_protocol::Rect;
use slint::winit_030::winit;
use std::cell::OnceCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

const ABOVE_MENU_BAR_AND_DOCK_LEVEL: isize = NSStatusWindowLevel + 1;
const FROSTED_BLUR_RADIUS: i64 = 80;
const IMPERCEPTIBLE_BLUR_RADIUS: i64 = 1;
const INSTALLED_BUNDLE: &str = "/Applications/Starfall.app";
const DRAG_ICON_SIDE: f64 = 64.0;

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

fn content_view(native: &winit::window::Window) -> Option<&NSView> {
    let RawWindowHandle::AppKit(handle) = native.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(unsafe { handle.ns_view.cast::<NSView>().as_ref() })
}

fn ns_window(native: &winit::window::Window) -> Option<Retained<NSWindow>> {
    content_view(native)?.window()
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

pub fn activate_app(pid: u32) -> bool {
    const ACTIVATE_IGNORING_OTHER_APPS: usize = 1 << 1;
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    let app: Option<Retained<NSObject>> = unsafe {
        msg_send![
            class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: pid
        ]
    };
    app.is_some_and(|app| unsafe {
        msg_send![&app, activateWithOptions: ACTIVATE_IGNORING_OTHER_APPS]
    })
}

pub fn desktop_scale(_native: &winit::window::Window) -> f64 {
    1.0
}

pub fn invalidate_shadow(native: &winit::window::Window) {
    if let Some(ns) = ns_window(native) {
        ns.invalidateShadow();
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "StarfallBundleDragSource"]
    struct BundleDragSource;

    unsafe impl NSObjectProtocol for BundleDragSource {}

    unsafe impl NSDraggingSource for BundleDragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operations(
            &self,
            _session: &NSDraggingSession,
            context: NSDraggingContext,
        ) -> NSDragOperation {
            offered_operations(context)
        }
    }
);

fn offered_operations(context: NSDraggingContext) -> NSDragOperation {
    if context == NSDraggingContext::OutsideApplication {
        NSDragOperation::Copy | NSDragOperation::Link | NSDragOperation::Generic
    } else {
        NSDragOperation::None
    }
}

fn drag_source(mtm: MainThreadMarker) -> Retained<BundleDragSource> {
    thread_local! {
        static SOURCE: OnceCell<Retained<BundleDragSource>> = const { OnceCell::new() };
    }
    SOURCE.with(|source| {
        source
            .get_or_init(|| unsafe { msg_send![BundleDragSource::alloc(mtm), init] })
            .clone()
    })
}

fn dragged_path(executable: &Path, installed: Option<&Path>) -> PathBuf {
    executable
        .ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .or(installed)
        .unwrap_or(executable)
        .to_path_buf()
}

pub fn begin_app_bundle_drag(native: &winit::window::Window) -> bool {
    start_bundle_drag(native).is_some()
}

fn start_bundle_drag(native: &winit::window::Window) -> Option<()> {
    let mtm = MainThreadMarker::new()?;
    let view = content_view(native)?;
    let window = view.window()?;
    let event = NSApplication::sharedApplication(mtm).currentEvent()?;
    let kind = event.r#type();
    if !(kind == NSEventType::LeftMouseDown || kind == NSEventType::LeftMouseDragged)
        || event.window(mtm)?.windowNumber() != window.windowNumber()
    {
        return None;
    }

    let executable = std::env::current_exe().ok()?;
    let executable = executable.canonicalize().unwrap_or(executable);
    let installed = Path::new(INSTALLED_BUNDLE);
    let path = dragged_path(&executable, installed.exists().then_some(installed));
    let text = NSString::from_str(path.to_str()?);
    let url = NSURL::fileURLWithPath_isDirectory(&text, path.is_dir());
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&text);
    let size = NSSize::new(DRAG_ICON_SIDE, DRAG_ICON_SIDE);
    icon.setSize(size);

    let cursor = view.convertPoint_fromView(event.locationInWindow(), None);
    let origin = NSPoint::new(
        cursor.x - DRAG_ICON_SIDE / 2.0,
        cursor.y - DRAG_ICON_SIDE / 2.0,
    );
    let item = NSDraggingItem::initWithPasteboardWriter(
        NSDraggingItem::alloc(),
        ProtocolObject::from_ref(&*url),
    );
    unsafe { item.setDraggingFrame_contents(NSRect::new(origin, size), Some(&icon)) };

    let source = drag_source(mtm);
    view.beginDraggingSessionWithItems_event_source(
        &NSArray::from_retained_slice(&[item]),
        &event,
        ProtocolObject::from_ref(&*source),
    );
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_is_not_an_app_is_never_activated() {
        assert!(!activate_app(u32::MAX));
        assert!(!activate_app(i32::MAX as u32));
    }

    #[test]
    fn drags_the_bundle_that_holds_the_running_binary() {
        let installed = Path::new(INSTALLED_BUNDLE);
        assert_eq!(
            dragged_path(
                Path::new("/Users/me/Apps/Starfall Beta.app/Contents/MacOS/starfall-hud"),
                Some(installed),
            ),
            Path::new("/Users/me/Apps/Starfall Beta.app")
        );
    }

    #[test]
    fn falls_back_to_the_installed_bundle_then_the_executable() {
        let loose = Path::new("/Users/me/.local/bin/starfall-hud");
        let installed = Path::new(INSTALLED_BUNDLE);
        assert_eq!(dragged_path(loose, Some(installed)), installed);
        assert_eq!(dragged_path(loose, None), loose);
    }

    #[test]
    fn offers_the_bundle_only_to_other_applications() {
        let outside = offered_operations(NSDraggingContext::OutsideApplication);
        assert!(outside.contains(NSDragOperation::Copy));
        assert!(!outside.contains(NSDragOperation::Move));
        assert!(!outside.contains(NSDragOperation::Delete));
        assert_eq!(
            offered_operations(NSDraggingContext::WithinApplication),
            NSDragOperation::None
        );
    }
}
