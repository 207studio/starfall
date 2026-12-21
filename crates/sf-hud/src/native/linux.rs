use sf_protocol::Rect;
use slint::winit_030::winit;
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use winit::dpi::PhysicalSize;
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, WindowLevel};

thread_local! {
    static SIZE_BEFORE_COVER: Cell<Option<PhysicalSize<u32>>> = const { Cell::new(None) };
}

pub fn adopt_floating_personality(native: &winit::window::Window) {
    native.set_fullscreen(None);
    if let Some(size) = SIZE_BEFORE_COVER.take() {
        resize_freely(native, size);
    }
    native.set_window_level(WindowLevel::AlwaysOnTop);
}

pub fn cover(native: &winit::window::Window, display: Rect) {
    let monitor = native
        .available_monitors()
        .min_by_key(|monitor| mismatch(monitor, display));
    if native.fullscreen().is_none() {
        SIZE_BEFORE_COVER.set(Some(native.inner_size()));
    }
    if let Some(monitor) = &monitor {
        resize_freely(native, monitor.size());
    }
    native.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
}

fn resize_freely(native: &winit::window::Window, size: PhysicalSize<u32>) {
    native.set_min_inner_size(None::<PhysicalSize<u32>>);
    native.set_max_inner_size(None::<PhysicalSize<u32>>);
    let _ = native.request_inner_size(size);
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

pub fn desktop_scale(native: &winit::window::Window) -> f64 {
    if on_wayland() {
        1.0
    } else {
        native.scale_factor()
    }
}

fn on_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
}

pub fn is_veiled(native: &winit::window::Window) -> bool {
    native.is_visible() == Some(false)
}

pub fn apply_veil(native: &winit::window::Window, veiled: bool) {
    let hideable = native.is_visible().is_some();
    native.set_visible(!veiled);
    if !hideable {
        let _ = native.set_cursor_hittest(!veiled);
    } else if !veiled {
        restore_personality(native);
    }
}

fn restore_personality(native: &winit::window::Window) {
    if let Some(cover) = native.fullscreen() {
        native.set_fullscreen(None);
        native.set_fullscreen(Some(cover));
    }
    native.set_window_level(WindowLevel::Normal);
    native.set_window_level(WindowLevel::AlwaysOnTop);
}

pub fn invalidate_shadow(_native: &winit::window::Window) {}

pub fn begin_app_bundle_drag(_native: &winit::window::Window) -> bool {
    false
}

unsafe extern "C" {
    fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW: c_int = 2;
static X_ERRORS: AtomicUsize = AtomicUsize::new(0);

struct Library(*mut c_void);

impl Library {
    fn open(name: &CStr) -> Option<Self> {
        let handle = unsafe { dlopen(name.as_ptr(), RTLD_NOW) };
        (!handle.is_null()).then_some(Self(handle))
    }

    unsafe fn get<F: Copy>(&self, symbol: &CStr) -> Option<F> {
        let address = unsafe { dlsym(self.0, symbol.as_ptr()) };
        (!address.is_null()).then(|| unsafe { std::mem::transmute_copy(&address) })
    }
}

pub fn opengl_available() -> bool {
    let wayland = on_wayland();
    let (library, connect, disconnect): (&CStr, &CStr, &CStr) = if wayland {
        (
            c"libwayland-client.so.0",
            c"wl_display_connect",
            c"wl_display_disconnect",
        )
    } else {
        (c"libX11.so.6", c"XOpenDisplay", c"XCloseDisplay")
    };
    let probe = || unsafe {
        let library = Library::open(library)?;
        let connect: unsafe extern "C" fn(*const c_char) -> *mut c_void = library.get(connect)?;
        let disconnect: unsafe extern "C" fn(*mut c_void) -> c_int = library.get(disconnect)?;
        let display = connect(null());
        if display.is_null() {
            return None;
        }
        let usable =
            (!wayland && glx_works(display) == Some(true)) || egl_works(display) == Some(true);
        disconnect(display);
        Some(usable)
    };
    probe() == Some(true)
}

unsafe fn glx_works(display: *mut c_void) -> Option<bool> {
    const RGBA_DOUBLE_BUFFERED: [c_int; 3] = [4, 5, 0];
    type QueryExtension = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> c_int;
    type ChooseVisual = unsafe extern "C" fn(*mut c_void, c_int, *mut c_int) -> *mut c_void;
    type CreateContext =
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, c_int) -> *mut c_void;
    type IsDirect = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
    type DestroyContext = unsafe extern "C" fn(*mut c_void, *mut c_void);
    type ErrorHandler = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
    type SetErrorHandler = unsafe extern "C" fn(Option<ErrorHandler>) -> Option<ErrorHandler>;
    unsafe extern "C" fn count_x_error(_display: *mut c_void, _event: *mut c_void) -> c_int {
        X_ERRORS.fetch_add(1, Ordering::Relaxed);
        0
    }
    let gl = Library::open(c"libGL.so.1")?;
    let x = Library::open(c"libX11.so.6")?;
    unsafe {
        let query: QueryExtension = gl.get(c"glXQueryExtension")?;
        let choose: ChooseVisual = gl.get(c"glXChooseVisual")?;
        let create: CreateContext = gl.get(c"glXCreateContext")?;
        let is_direct: IsDirect = gl.get(c"glXIsDirect")?;
        let destroy: DestroyContext = gl.get(c"glXDestroyContext")?;
        let default_screen: unsafe extern "C" fn(*mut c_void) -> c_int =
            x.get(c"XDefaultScreen")?;
        let free: unsafe extern "C" fn(*mut c_void) -> c_int = x.get(c"XFree")?;
        let sync: unsafe extern "C" fn(*mut c_void, c_int) -> c_int = x.get(c"XSync")?;
        let on_error: SetErrorHandler = x.get(c"XSetErrorHandler")?;
        let (mut error, mut event) = (0, 0);
        if query(display, &mut error, &mut event) == 0 {
            return Some(false);
        }
        let mut wanted = RGBA_DOUBLE_BUFFERED;
        let visual = choose(display, default_screen(display), wanted.as_mut_ptr());
        if visual.is_null() {
            return Some(false);
        }
        let errors_before = X_ERRORS.load(Ordering::Relaxed);
        let previous = on_error(Some(count_x_error));
        let context = create(display, visual, null_mut(), 1);
        sync(display, 0);
        let refused = X_ERRORS.load(Ordering::Relaxed) != errors_before;
        let direct = !refused && !context.is_null() && is_direct(display, context) != 0;
        if !context.is_null() {
            destroy(display, context);
        }
        sync(display, 0);
        on_error(previous);
        free(visual);
        Some(direct)
    }
}

unsafe fn egl_works(native: *mut c_void) -> Option<bool> {
    type GetDisplay = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type Initialize = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> c_uint;
    type BindApi = unsafe extern "C" fn(c_uint) -> c_uint;
    type ChooseConfig = unsafe extern "C" fn(
        *mut c_void,
        *const c_int,
        *mut *mut c_void,
        c_int,
        *mut c_int,
    ) -> c_uint;
    type CreateContext =
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const c_int) -> *mut c_void;
    type DestroyContext = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_uint;
    type Terminate = unsafe extern "C" fn(*mut c_void) -> c_uint;
    const OPENGL_ES_API: c_uint = 0x30A0;
    const WINDOW_ES2_CONFIG: [c_int; 5] = [0x3033, 0x0004, 0x3040, 0x0004, 0x3038];
    const ES2_CONTEXT: [c_int; 3] = [0x3098, 2, 0x3038];
    let egl = Library::open(c"libEGL.so.1")?;
    unsafe {
        let get_display: GetDisplay = egl.get(c"eglGetDisplay")?;
        let initialize: Initialize = egl.get(c"eglInitialize")?;
        let bind: BindApi = egl.get(c"eglBindAPI")?;
        let choose: ChooseConfig = egl.get(c"eglChooseConfig")?;
        let create: CreateContext = egl.get(c"eglCreateContext")?;
        let destroy: DestroyContext = egl.get(c"eglDestroyContext")?;
        let terminate: Terminate = egl.get(c"eglTerminate")?;
        let display = get_display(native);
        let (mut major, mut minor) = (0, 0);
        if display.is_null() || initialize(display, &mut major, &mut minor) == 0 {
            return Some(false);
        }
        let mut config = null_mut();
        let mut found = 0;
        let mut usable = false;
        if bind(OPENGL_ES_API) != 0
            && choose(
                display,
                WINDOW_ES2_CONFIG.as_ptr(),
                &mut config,
                1,
                &mut found,
            ) != 0
            && found > 0
        {
            let context = create(display, config, null_mut(), ES2_CONTEXT.as_ptr());
            usable = !context.is_null();
            if usable {
                destroy(display, context);
            }
        }
        terminate(display);
        Some(usable)
    }
}
