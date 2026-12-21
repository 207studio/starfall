use super::*;
use anyhow::{anyhow, bail};
use core_foundation::{
    array::CFArray,
    base::{CFType, CFTypeRef as Ref, TCFType},
    boolean::CFBoolean,
    dictionary::CFDictionary,
    number::CFNumber,
    string::CFString,
    url::CFURL,
};
use core_graphics::{
    display::CGDisplay,
    geometry::{CGPoint, CGRect, CGSize},
    window,
};
use std::{
    collections::{HashMap, VecDeque},
    ffi::c_void,
    ptr::null,
    sync::atomic::{AtomicU64, Ordering},
};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: Ref;
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: Ref) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> Ref;
    fn AXUIElementCreateSystemWide() -> Ref;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementGetPid(element: Ref, pid: *mut i32) -> i32;
    fn AXUIElementCopyAttributeValue(element: Ref, attribute: Ref, value: *mut Ref) -> i32;
    fn AXUIElementCopyActionNames(element: Ref, names: *mut Ref) -> i32;
    fn AXUIElementPerformAction(element: Ref, action: Ref) -> i32;
    fn AXUIElementSetAttributeValue(element: Ref, attribute: Ref, value: Ref) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(value: Ref, kind: u32, dest: *mut c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFBundleCopyInfoDictionaryForURL(url: Ref) -> Ref;
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithURL(url: Ref, options: Ref) -> Ref;
    fn CGImageSourceCreateImageAtIndex(source: Ref, index: usize, options: Ref) -> Ref;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGWindowListCreateImage(
        bounds: CGRect,
        options: u32,
        window: u32,
        image_options: u32,
    ) -> Ref;
    fn CGImageGetWidth(image: Ref) -> usize;
    fn CGImageGetHeight(image: Ref) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bpc: usize,
        stride: usize,
        space: Ref,
        info: u32,
    ) -> Ref;
    fn CGContextDrawImage(context: Ref, rect: CGRect, image: Ref);
    fn CGEventCreate(source: Ref) -> Ref;
    fn CGEventGetLocation(event: Ref) -> CGPoint;
    fn CGEventSetLocation(event: Ref, p: CGPoint);
    fn CGEventPost(tap: u32, event: Ref);
    fn CGEventPostToPid(pid: i32, event: Ref);
    fn CGEventCreateMouseEvent(source: Ref, kind: u32, p: CGPoint, button: u32) -> Ref;
    fn CGEventCreateKeyboardEvent(source: Ref, code: u16, down: bool) -> Ref;
    fn CGEventCreateScrollWheelEvent2(
        source: Ref,
        units: u32,
        count: u32,
        dy: i32,
        dx: i32,
        z: i32,
    ) -> Ref;
    fn CGEventKeyboardSetUnicodeString(event: Ref, len: usize, text: *const u16);
    fn CGEventSetIntegerValueField(event: Ref, field: u32, value: i64);
    fn CGEventSetFlags(event: Ref, flags: u64);
}

unsafe extern "C" {
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

unsafe fn owned(raw: Ref) -> Option<CFType> {
    (!raw.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(raw) })
}

fn string(value: CFType) -> Option<String> {
    value.downcast_into::<CFString>().map(|s| s.to_string())
}

fn item(dict: &CFDictionary, key: &str) -> Option<CFType> {
    let key = CFString::new(key);
    let raw = *dict.find(key.as_CFTypeRef())?;
    Some(unsafe { CFType::wrap_under_get_rule(raw) })
}

fn bundle_id(pid: u32) -> Option<String> {
    let mut path = [0u8; 4096];
    let len = unsafe { proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    if len <= 0 {
        return None;
    }
    let path = std::str::from_utf8(path.get(..len as usize)?).ok()?;
    let (app, _) = path.split_once(".app/")?;
    let url = CFURL::from_path(format!("{app}.app"), true)?;
    let info = unsafe { owned(CFBundleCopyInfoDictionaryForURL(url.as_CFTypeRef())) }?
        .downcast_into::<CFDictionary>()?;
    string(item(&info, "CFBundleIdentifier")?)
}

fn rect(p: CGPoint, s: CGSize) -> Rect {
    Rect::new(
        p.x.floor() as i32,
        p.y.floor() as i32,
        ((p.x + s.width).ceil() - p.x.floor()) as u32,
        ((p.y + s.height).ceil() - p.y.floor()) as u32,
    )
}

fn display(id: u32) -> DisplayInfo {
    let d = CGDisplay::new(id);
    let bounds = d.bounds();
    let mode = d.display_mode();
    let width_px = mode
        .as_ref()
        .map_or_else(|| d.pixels_wide(), |m| m.pixel_width()) as u32;
    let height_px = mode
        .as_ref()
        .map_or_else(|| d.pixels_high(), |m| m.pixel_height()) as u32;
    DisplayInfo {
        id,
        width_px,
        height_px,
        width_pt: bounds.size.width as f32,
        height_pt: bounds.size.height as f32,
        origin_x: bounds.origin.x as i32,
        origin_y: bounds.origin.y as i32,
        scale_factor: width_px as f32 / bounds.size.width as f32,
    }
}

struct Element(CFType);

impl Element {
    fn from(value: CFType) -> Option<Self> {
        (value.type_of() == unsafe { AXUIElementGetTypeID() }).then_some(Self(value))
    }
    fn raw(&self) -> Ref {
        self.0.as_CFTypeRef()
    }

    fn get(&self, key: &str) -> std::result::Result<CFType, i32> {
        let mut raw = null();
        let status = unsafe {
            AXUIElementCopyAttributeValue(self.raw(), CFString::new(key).as_CFTypeRef(), &mut raw)
        };
        if status != 0 {
            return Err(status);
        }
        unsafe { owned(raw) }.ok_or(-25212)
    }
    fn text(&self, key: &str) -> Option<String> {
        self.get(key).ok().and_then(string)
    }
    fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key)
            .ok()
            .and_then(|v| v.downcast_into::<CFBoolean>())
            .map_or(default, bool::from)
    }
    fn bounds(&self) -> Rect {
        let mut p = CGPoint::new(0., 0.);
        let mut s = CGSize::new(0., 0.);
        for (key, kind, dest) in [
            ("AXPosition", 1, (&mut p as *mut CGPoint).cast()),
            ("AXSize", 2, (&mut s as *mut CGSize).cast()),
        ] {
            let Ok(v) = self.get(key) else {
                return Rect::new(0, 0, 0, 0);
            };
            if v.type_of() != unsafe { AXValueGetTypeID() }
                || !unsafe { AXValueGetValue(v.as_CFTypeRef(), kind, dest) }
            {
                return Rect::new(0, 0, 0, 0);
            }
        }
        rect(p, s)
    }
    fn actions(&self) -> Vec<String> {
        let mut raw = null();
        if unsafe { AXUIElementCopyActionNames(self.raw(), &mut raw) } != 0 {
            return vec![];
        }
        let Some(names) = unsafe { owned(raw) }.and_then(|v| v.downcast_into::<CFArray>()) else {
            return vec![];
        };
        names
            .iter()
            .filter_map(|r| string(unsafe { CFType::wrap_under_get_rule(*r) }))
            .collect()
    }
    fn node(&self, index: usize, children_count: u32) -> UiNode {
        let role = self.text("AXRole").unwrap_or_default();
        let subrole = match self.get("AXSubrole") {
            Ok(v) => string(v),
            Err(-25205 | -25212) => Some(String::new()),
            Err(_) => None,
        };
        let secure = role == "AXSecureTextField"
            || subrole.as_deref() == Some("AXSecureTextField")
            || (subrole.is_none() && matches!(role.as_str(), "AXTextField" | "AXTextArea" | ""));
        let role = match (role.as_str(), subrole.as_deref()) {
            ("AXSearchField", _) | (_, Some("AXSearchField")) => UiRole::SearchField,
            ("AXWindow", Some("AXDialog")) | ("AXSheet", _) => UiRole::Dialog,
            ("AXWindow", _) => UiRole::Window,
            ("AXButton", _) => UiRole::Button,
            ("AXTextField" | "AXSecureTextField", _) => UiRole::TextField,
            ("AXTextArea", _) => UiRole::TextArea,
            ("AXLink", _) => UiRole::Link,
            ("AXMenuItem", _) => UiRole::MenuItem,
            ("AXTab", _) => UiRole::Tab,
            ("AXCheckBox", _) => UiRole::CheckBox,
            ("AXRadioButton", _) => UiRole::RadioButton,
            ("AXComboBox", _) => UiRole::ComboBox,
            ("AXList" | "AXTable" | "AXOutline", _) => UiRole::List,
            ("AXRow" | "AXListItem", _) => UiRole::ListItem,
            ("AXStaticText", _) => UiRole::StaticText,
            ("AXImage", _) => UiRole::Image,
            ("AXGroup", _) => UiRole::Group,
            ("AXScrollArea", _) => UiRole::ScrollArea,
            ("AXToolbar", _) => UiRole::Toolbar,
            _ => UiRole::Unknown,
        };
        let name = ["AXTitle", "AXDescription", "AXPlaceholderValue"]
            .iter()
            .filter_map(|k| self.text(k))
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        let value = if secure { None } else { self.text("AXValue") };
        UiNode {
            ref_id: format!("@e{index}"),
            role,
            name,
            value,
            bounds: self.bounds(),
            enabled: self.flag("AXEnabled", true),
            focused: self.flag("AXFocused", false),
            secure,
            actions: self.actions(),
            children_count,
        }
    }
    fn action(&self, cmd: &ActionCommand) -> Option<&'static str> {
        use ActionCommand::*;
        let set = |key: &str, v: Ref| unsafe {
            AXUIElementSetAttributeValue(self.raw(), CFString::new(key).as_CFTypeRef(), v) == 0
        };
        match cmd {
            ClickRef {
                button: MouseButton::Left,
                count: 1,
                ..
            } => (unsafe {
                AXUIElementPerformAction(self.raw(), CFString::new("AXPress").as_CFTypeRef())
            } == 0)
                .then_some("AXPress"),
            FocusRef { .. } => {
                set("AXFocused", CFBoolean::true_value().as_CFTypeRef()).then_some("AXFocus")
            }
            TypeRef { text, .. } => {
                let _ = set("AXFocused", CFBoolean::true_value().as_CFTypeRef());
                set("AXValue", CFString::new(text).as_CFTypeRef()).then_some("AXValue")
            }
            _ => None,
        }
    }
}

fn focused_pid() -> Option<u32> {
    if !unsafe { AXIsProcessTrusted() } {
        return None;
    }
    let system = Element::from(unsafe { owned(AXUIElementCreateSystemWide()) }?)?;
    let app = Element::from(system.get("AXFocusedApplication").ok()?)?;
    let mut pid = 0;
    (unsafe { AXUIElementGetPid(app.raw(), &mut pid) } == 0 && pid > 0).then_some(pid as u32)
}

fn walk(pid: u32, budget: usize) -> Result<Vec<(UiNode, Element)>> {
    ensure!(
        unsafe { AXIsProcessTrusted() },
        "accessibility permission required"
    );
    let app = unsafe { owned(AXUIElementCreateApplication(pid.try_into()?)) }
        .and_then(Element::from)
        .context("AX application unavailable")?;
    let root = app
        .get("AXFocusedWindow")
        .ok()
        .and_then(Element::from)
        .unwrap_or(app);
    let mut pending = VecDeque::from([root]);
    let mut result = Vec::new();
    while let Some(element) = pending.pop_front() {
        let children = element
            .get("AXChildren")
            .ok()
            .and_then(|v| v.downcast_into::<CFArray>());
        let count = children.as_ref().map_or(0, |c| c.len() as u32);
        let node = element.node(result.len() + 1, count);
        if !node.secure
            && let Some(children) = children
        {
            let remaining = budget.saturating_sub(result.len() + pending.len() + 1);
            pending.extend(
                children
                    .iter()
                    .take(remaining)
                    .filter_map(|r| Element::from(unsafe { CFType::wrap_under_get_rule(*r) })),
            );
        }
        result.push((node, element));
        if result.len() >= budget {
            break;
        }
    }
    Ok(result)
}

#[derive(Debug)]
struct WindowServerUnavailable;

impl std::fmt::Display for WindowServerUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("window server unavailable")
    }
}
impl std::error::Error for WindowServerUnavailable {}

fn window_stack(app: Option<&str>) -> Result<Vec<WindowInfo>> {
    let list = window::copy_window_info(
        window::kCGWindowListOptionOnScreenOnly | window::kCGWindowListExcludeDesktopElements,
        0,
    )
    .ok_or(WindowServerUnavailable)?;
    let mut windows = Vec::new();
    let mut bundles = HashMap::new();
    for raw in list.iter() {
        let d = unsafe { CFType::wrap_under_get_rule(*raw) }
            .downcast_into::<CFDictionary>()
            .context("invalid window entry")?;
        let number = |key| item(&d, key)?.downcast_into::<CFNumber>()?.to_i32();
        let pid = number("kCGWindowOwnerPID").context("missing window PID")? as u32;
        let layer = number("kCGWindowLayer").context("missing window layer")?;
        if item(&d, "kCGWindowAlpha")
            .and_then(|v| v.downcast_into::<CFNumber>())
            .and_then(|n| n.to_f64())
            == Some(0.)
        {
            continue;
        }
        let bounds = item(&d, "kCGWindowBounds")
            .and_then(|v| v.downcast_into::<CFDictionary>())
            .and_then(|d| CGRect::from_dict_representation(&d))
            .context("invalid window bounds")?;
        let owner_name = item(&d, "kCGWindowOwnerName")
            .and_then(string)
            .unwrap_or_default();
        let title = item(&d, "kCGWindowName")
            .and_then(string)
            .unwrap_or_default();
        let is_target = app.is_some_and(|name| {
            !name.trim().is_empty()
                && (name.eq_ignore_ascii_case(&owner_name)
                    || name.parse::<u32>() == Ok(pid)
                    || (name.contains('.')
                        && bundles
                            .entry(pid)
                            .or_insert_with(|| bundle_id(pid))
                            .as_deref()
                            .is_some_and(|id| name.eq_ignore_ascii_case(id))))
        });
        windows.push(WindowInfo {
            pid,
            owner_name,
            title,
            bounds: rect(bounds.origin, bounds.size),
            layer,
            is_target,
            is_own: pid == std::process::id(),
        });
    }
    if app.is_none() {
        let front = focused_pid().or_else(|| windows.iter().find(|w| w.layer == 0).map(|w| w.pid));
        for w in &mut windows {
            w.is_target = Some(w.pid) == front;
        }
    }
    Ok(windows)
}

fn screenshot_fallback(number: usize) -> Result<CFType> {
    use std::{fs, os::unix::fs::DirBuilderExt, process::Command};
    let dir = std::env::temp_dir().join(format!("sf-os-{}", sf_protocol::new_id()));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let file = dir.join("display.png");
    let result = (|| {
        let status = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-t", "png", "-D", &number.to_string()])
            .arg(&file)
            .status()?;
        ensure!(status.success(), "screencapture failed");
        let url = CFURL::from_path(&file, false).context("invalid image path")?;
        let source = unsafe { owned(CGImageSourceCreateWithURL(url.as_CFTypeRef(), null())) }
            .context("unreadable PNG")?;
        unsafe {
            owned(CGImageSourceCreateImageAtIndex(
                source.as_CFTypeRef(),
                0,
                null(),
            ))
        }
        .context("invalid PNG")
    })();
    let cleanup = fs::remove_file(file);
    fs::remove_dir(dir)?;
    let image = result?;
    cleanup?;
    Ok(image)
}

fn capture(mut d: DisplayInfo, number: usize) -> Result<RawFrame> {
    let bounds = CGDisplay::new(d.id).bounds();
    let image = match unsafe {
        owned(CGWindowListCreateImage(
            bounds,
            window::kCGWindowListOptionOnScreenOnly,
            0,
            window::kCGWindowImageBestResolution,
        ))
    } {
        Some(image) => image,
        None => screenshot_fallback(number)?,
    };
    let w = unsafe { CGImageGetWidth(image.as_CFTypeRef()) };
    let h = unsafe { CGImageGetHeight(image.as_CFTypeRef()) };
    ensure!(
        w > 0 && h > 0 && w <= 32768 && h <= 32768,
        "invalid capture dimensions"
    );
    d.width_px = w.try_into()?;
    d.height_px = h.try_into()?;
    d.scale_factor = w as f32 / d.width_pt;
    let mut pixels = vec![0; w * h * 4];
    let rgb = unsafe { owned(CGColorSpaceCreateDeviceRGB()) }.context("RGB unavailable")?;
    let bgra = core_graphics::base::kCGBitmapByteOrder32Little
        | core_graphics::base::kCGImageAlphaPremultipliedFirst;
    let context = unsafe {
        owned(CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            w,
            h,
            8,
            w * 4,
            rgb.as_CFTypeRef(),
            bgra,
        ))
    }
    .context("bitmap unavailable")?;
    let dest = CGRect::new(&CGPoint::new(0., 0.), &CGSize::new(w as f64, h as f64));
    unsafe { CGContextDrawImage(context.as_CFTypeRef(), dest, image.as_CFTypeRef()) };
    drop(context);
    RawFrame::new(d, pixels, now())
}

fn masks(ids: &[String]) -> Result<Vec<Rect>> {
    let mut masks = Vec::new();
    let mut cache = HashMap::new();
    for w in window_stack(Some(""))? {
        let bundle = cache.entry(w.pid).or_insert_with(|| bundle_id(w.pid));
        if excluded(&w.owner_name, ids)
            || bundle.as_deref().is_some_and(|id| excluded(id, ids))
            || w.owner_name.is_empty()
        {
            masks.push(w.bounds);
        }
    }
    Ok(masks)
}

#[derive(Default)]
pub struct MacOsBackend {
    seq: AtomicU64,
    inputs: Mutex<Inputs>,
}

impl MacOsBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl OsBackend for MacOsBackend {
    fn os_name(&self) -> &'static str {
        "macos"
    }
    fn check_permissions(&self, prompt: bool) -> PermissionState {
        let accessibility = if prompt {
            let key = unsafe { CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt.cast()) };
            let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::true_value())]);
            unsafe { AXIsProcessTrustedWithOptions(options.as_CFTypeRef()) }
        } else {
            unsafe { AXIsProcessTrusted() }
        };
        let screen_recording = core_graphics::access::ScreenCaptureAccess.preflight();
        let input_monitoring = unsafe { CGPreflightListenEventAccess() };
        PermissionState {
            accessibility,
            screen_recording,
            input_monitoring,
            tier0_ax_ready: accessibility,
            note: if accessibility {
                "Accessibility enabled"
            } else {
                "Grant Accessibility in Privacy & Security"
            }
            .into(),
        }
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        let mut ids = CGDisplay::active_displays()
            .map_err(|e| anyhow!("display enumeration failed ({e:?})"))?;
        let main = CGDisplay::main().id;
        ids.sort_by_key(|&id| id != main);
        Ok(ids.into_iter().map(display).collect())
    }
    fn windows(&self, app: Option<&str>) -> Result<Vec<WindowInfo>> {
        window_stack(app)
    }
    fn capture_tree(&self, app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
        let windows = self.windows(app)?;
        let w = target(&windows)?;
        let nodes = walk(w.pid, limit(max_nodes))?
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        let d = self
            .displays()?
            .into_iter()
            .find(|d| {
                contains(
                    Rect::new(
                        d.origin_x,
                        d.origin_y,
                        d.width_pt as u32,
                        d.height_pt as u32,
                    ),
                    center(w.bounds),
                )
            })
            .unwrap_or_else(|| display(CGDisplay::main().id));
        snapshot(
            w,
            d,
            nodes,
            self.seq.fetch_add(1, Ordering::Relaxed) + 1,
            now(),
        )
    }
    fn capture_screen(&self, id: Option<u32>, ids: &[String]) -> Result<RawFrame> {
        ensure!(
            core_graphics::access::ScreenCaptureAccess.preflight(),
            "screen recording permission required"
        );
        let (i, d) = self
            .displays()?
            .into_iter()
            .enumerate()
            .find(|(_, d)| id.is_none_or(|id| id == d.id))
            .context("unknown display")?;
        let before = masks(ids)?;
        let mut frame = capture(d, i + 1)?;
        for r in before.into_iter().chain(masks(ids)?) {
            frame.fill(r, [0, 0, 0, 255]);
        }
        Ok(frame)
    }
    fn execute(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
        app: Option<&str>,
    ) -> Result<ExecOutcome> {
        let resolved = node_for(cmd, tree)?;
        let node = resolved.map(|(_, n)| n);
        if let Some(out) = ExecOutcome::local(cmd, mode, node) {
            return Ok(out);
        }
        ensure!(
            unsafe { AXIsProcessTrusted() },
            "accessibility permission required"
        );
        let mut inputs = self.inputs.lock().unwrap();
        if matches!(
            cmd,
            ActionCommand::Release { .. } | ActionCommand::ReleaseMouse
        ) {
            return inputs.release(cmd);
        }
        let windows = self.windows(app)?;
        let pid = target(&windows)?.pid;
        ensure!(tree.is_none_or(|t| t.app_pid == pid), "target PID changed");
        let mut path = points(cmd, node);
        if let Some((index, n)) = resolved {
            let (live, element) = walk(pid, index + 1)?
                .pop()
                .context("missing live element")?;
            ensure!(same_node(&live, n), "stale UI reference");
            if mode == InputMode::Background
                && let Some(via) = element.action(cmd)
            {
                return Ok(ExecOutcome::success(via, path.last().copied()));
            }
            ensure!(n.bounds.area() > 0, "reference has no clickable bounds");
        }
        if matches!(cmd, ActionCommand::HoldMouse { .. }) {
            path.push(if mode == InputMode::Background {
                inputs
                    .pointer
                    .filter(|(owner, _)| *owner == pid)
                    .map(|(_, p)| p)
                    .unwrap_or(center(target(&windows)?.bounds))
            } else {
                cursor()?
            });
        }
        if mode == InputMode::Drive {
            let stack = self.windows(None)?;
            for &p in &path {
                if let Some(out) = blocked(&stack, pid, p) {
                    return Ok(out);
                }
            }
            if (path.is_empty() || matches!(cmd, ActionCommand::TypeRef { .. }))
                && focused_pid() != Some(pid)
            {
                return Ok(ExecOutcome::refused("keyboard target is not frontmost"));
            }
        }
        let route = Route {
            pid: pid.try_into()?,
            background: mode == InputMode::Background,
        };
        let point = path.last().copied();
        inputs.dispatch(cmd, route, point)?;
        if mode == InputMode::Background
            && let Some(p) = point
        {
            inputs.pointer = Some((pid, p));
        }
        Ok(ExecOutcome::success(route.name(), point))
    }
    fn release_all(&self) -> Result<()> {
        self.inputs.lock().unwrap().release_all()
    }
}

fn cursor() -> Result<Point> {
    let event = unsafe { owned(CGEventCreate(null())) }.context("cursor unavailable")?;
    let p = unsafe { CGEventGetLocation(event.as_CFTypeRef()) };
    Ok(Point {
        x: p.x as i32,
        y: p.y as i32,
    })
}

fn key_code(key: &str) -> Result<u16> {
    use core_graphics::event::KeyCode as K;
    Ok(match key.to_ascii_lowercase().as_str() {
        "cmd" | "command" | "meta" | "super" => K::COMMAND,
        "shift" => K::SHIFT,
        "option" | "alt" => K::OPTION,
        "control" | "ctrl" => K::CONTROL,
        "return" | "enter" => K::RETURN,
        "tab" => K::TAB,
        "space" | " " => K::SPACE,
        "backspace" => K::DELETE,
        "esc" | "escape" => K::ESCAPE,
        "left" => K::LEFT_ARROW,
        "right" => K::RIGHT_ARROW,
        "up" => K::UP_ARROW,
        "down" => K::DOWN_ARROW,
        "delete" => K::FORWARD_DELETE,
        "home" => K::HOME,
        "end" => K::END,
        "pageup" => K::PAGE_UP,
        "pagedown" => K::PAGE_DOWN,
        "f1" => K::F1,
        "f2" => K::F2,
        "f3" => K::F3,
        "f4" => K::F4,
        "f5" => K::F5,
        "f6" => K::F6,
        "f7" => K::F7,
        "f8" => K::F8,
        "f9" => K::F9,
        "f10" => K::F10,
        "f11" => K::F11,
        "f12" => K::F12,
        "a" => K::ANSI_A,
        "b" => K::ANSI_B,
        "c" => K::ANSI_C,
        "d" => K::ANSI_D,
        "e" => K::ANSI_E,
        "f" => K::ANSI_F,
        "g" => K::ANSI_G,
        "h" => K::ANSI_H,
        "i" => K::ANSI_I,
        "j" => K::ANSI_J,
        "k" => K::ANSI_K,
        "l" => K::ANSI_L,
        "m" => K::ANSI_M,
        "n" => K::ANSI_N,
        "o" => K::ANSI_O,
        "p" => K::ANSI_P,
        "q" => K::ANSI_Q,
        "r" => K::ANSI_R,
        "s" => K::ANSI_S,
        "t" => K::ANSI_T,
        "u" => K::ANSI_U,
        "v" => K::ANSI_V,
        "w" => K::ANSI_W,
        "x" => K::ANSI_X,
        "y" => K::ANSI_Y,
        "z" => K::ANSI_Z,
        "0" => K::ANSI_0,
        "1" => K::ANSI_1,
        "2" => K::ANSI_2,
        "3" => K::ANSI_3,
        "4" => K::ANSI_4,
        "5" => K::ANSI_5,
        "6" => K::ANSI_6,
        "7" => K::ANSI_7,
        "8" => K::ANSI_8,
        "9" => K::ANSI_9,
        "=" => K::ANSI_EQUAL,
        "-" => K::ANSI_MINUS,
        "]" => K::ANSI_RIGHT_BRACKET,
        "[" => K::ANSI_LEFT_BRACKET,
        "'" => K::ANSI_QUOTE,
        ";" => K::ANSI_SEMICOLON,
        "\\" => K::ANSI_BACKSLASH,
        "," => K::ANSI_COMMA,
        "/" => K::ANSI_SLASH,
        "." => K::ANSI_PERIOD,
        "`" => K::ANSI_GRAVE,
        _ => bail!("unknown key"),
    })
}
fn modifier(code: u16) -> u64 {
    use core_graphics::event::{CGEventFlags as Flags, KeyCode as K};
    match code {
        K::COMMAND => Flags::CGEventFlagCommand.bits(),
        K::SHIFT => Flags::CGEventFlagShift.bits(),
        K::OPTION => Flags::CGEventFlagAlternate.bits(),
        K::CONTROL => Flags::CGEventFlagControl.bits(),
        _ => 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Route {
    pid: i32,
    background: bool,
}

impl Route {
    fn name(self) -> &'static str {
        if self.background {
            "CGEventPostToPid"
        } else {
            "CGEventPost"
        }
    }
    fn post(self, event: &CFType, flags: u64) {
        unsafe {
            CGEventSetFlags(event.as_CFTypeRef(), flags);
            if self.background {
                CGEventPostToPid(self.pid, event.as_CFTypeRef());
            } else {
                CGEventPost(
                    core_graphics::event::CGEventTapLocation::HID as u32,
                    event.as_CFTypeRef(),
                );
            }
        }
    }
}
fn keyboard(code: u16, down: bool) -> Result<CFType> {
    unsafe { owned(CGEventCreateKeyboardEvent(null(), code, down)) }
        .context("cannot create keyboard event")
}

enum Motion {
    Down,
    Up,
    Move,
    Drag,
}
fn mouse(p: Point, button: MouseButton, motion: Motion, count: u8) -> Result<CFType> {
    use core_graphics::event::{CGEventType as E, EventField};
    let (id, down, up, drag) = match button {
        MouseButton::Left => (0, E::LeftMouseDown, E::LeftMouseUp, E::LeftMouseDragged),
        MouseButton::Right => (1, E::RightMouseDown, E::RightMouseUp, E::RightMouseDragged),
        MouseButton::Middle => (2, E::OtherMouseDown, E::OtherMouseUp, E::OtherMouseDragged),
    };
    let kind = match motion {
        Motion::Down => down,
        Motion::Up => up,
        Motion::Move => E::MouseMoved,
        Motion::Drag => drag,
    };
    let event = unsafe {
        owned(CGEventCreateMouseEvent(
            null(),
            kind as u32,
            CGPoint::new(p.x.into(), p.y.into()),
            id,
        ))
    }
    .context("cannot create mouse event")?;
    unsafe {
        CGEventSetIntegerValueField(
            event.as_CFTypeRef(),
            EventField::MOUSE_EVENT_CLICK_STATE,
            count.into(),
        )
    };
    Ok(event)
}

#[derive(Default)]
struct Inputs {
    keys: Vec<(Route, u16)>,
    button: Option<(Route, MouseButton, Point)>,
    pointer: Option<(u32, Point)>,
}

impl Inputs {
    fn flags(&self, r: Route) -> u64 {
        self.keys
            .iter()
            .filter(|(route, _)| *route == r)
            .fold(0, |f, (_, k)| f | modifier(*k))
    }
    fn dispatch(&mut self, cmd: &ActionCommand, r: Route, p: Option<Point>) -> Result<()> {
        use ActionCommand::*;
        let point = || p.context("missing pointer position");
        let flags = self.flags(r);
        let click = |button, count| -> Result<()> {
            for i in 1..=count {
                let down = mouse(point()?, button, Motion::Down, i)?;
                let up = mouse(point()?, button, Motion::Up, i)?;
                r.post(&down, flags);
                r.post(&up, flags);
            }
            Ok(())
        };
        match cmd {
            Click { button, count, .. } | ClickRef { button, count, .. } => click(*button, *count)?,
            DoubleClick { .. } => click(MouseButton::Left, 2)?,
            FocusRef { .. } => click(MouseButton::Left, 1)?,
            Type { text } | TypeRef { text, .. } => {
                if matches!(cmd, TypeRef { .. }) {
                    click(MouseButton::Left, 1)?;
                }
                for ch in text.chars() {
                    let mut buf = [0; 2];
                    let units = ch.encode_utf16(&mut buf);
                    let pair = [keyboard(0, true)?, keyboard(0, false)?];
                    for event in pair {
                        unsafe {
                            CGEventKeyboardSetUnicodeString(
                                event.as_CFTypeRef(),
                                units.len(),
                                units.as_ptr(),
                            )
                        };
                        r.post(&event, flags);
                    }
                }
            }
            Move { .. } => {
                let event = if let Some((route, b, pos)) = &mut self.button {
                    ensure!(*route == r, "mouse held on another target");
                    *pos = point()?;
                    mouse(*pos, *b, Motion::Drag, 1)?
                } else {
                    mouse(point()?, MouseButton::Left, Motion::Move, 0)?
                };
                r.post(&event, flags);
            }
            Drag { x1, y1, .. } => {
                ensure!(self.button.is_none(), "mouse already held");
                let b = MouseButton::Left;
                let events = [
                    mouse(Point { x: *x1, y: *y1 }, b, Motion::Down, 1)?,
                    mouse(point()?, b, Motion::Drag, 1)?,
                    mouse(point()?, b, Motion::Up, 1)?,
                ];
                for event in events {
                    r.post(&event, flags);
                }
            }
            Scroll { dx, dy, .. } => {
                let p = point()?;
                let event =
                    unsafe { owned(CGEventCreateScrollWheelEvent2(null(), 0, 2, *dy, *dx, 0)) }
                        .context("cannot create scroll event")?;
                unsafe {
                    CGEventSetLocation(event.as_CFTypeRef(), CGPoint::new(p.x.into(), p.y.into()))
                };
                r.post(&event, flags);
            }
            HoldMouse { button } => {
                ensure!(self.button.is_none(), "mouse already held");
                let p = point()?;
                r.post(&mouse(p, *button, Motion::Down, 1)?, flags);
                self.button = Some((r, *button, p));
            }
            Hold { key } => {
                let k = key_code(key)?;
                ensure!(
                    !self.keys.iter().any(|(_, code)| *code == k),
                    "key already held"
                );
                r.post(&keyboard(k, true)?, flags | modifier(k));
                self.keys.push((r, k));
            }
            Press { keys } => {
                let mut pairs = Vec::new();
                for key in keys {
                    let k = key_code(key)?;
                    ensure!(
                        !self.keys.iter().any(|(_, code)| *code == k),
                        "key already held"
                    );
                    pairs.push((k, keyboard(k, true)?, keyboard(k, false)?));
                }
                let mut active = flags;
                for (k, down, _) in &pairs {
                    active |= modifier(*k);
                    r.post(down, active);
                }
                for (k, _, up) in pairs.into_iter().rev() {
                    active &= !modifier(k);
                    r.post(&up, active);
                }
            }
            _ => bail!("not an input command"),
        }
        Ok(())
    }
    fn key_up(&mut self, index: usize) -> Result<Route> {
        let (r, k) = self.keys[index];
        let event = keyboard(k, false)?;
        self.keys.remove(index);
        r.post(&event, self.flags(r));
        Ok(r)
    }
    fn release(&mut self, cmd: &ActionCommand) -> Result<ExecOutcome> {
        let mut via = "local";
        if let ActionCommand::Release { key } = cmd {
            let k = key_code(key)?;
            if let Some(i) = self.keys.iter().position(|(_, code)| *code == k) {
                via = self.key_up(i)?.name();
            }
        } else if let Some((r, b, p)) = self.button {
            let p = if r.background {
                p
            } else {
                cursor().unwrap_or(p)
            };
            r.post(&mouse(p, b, Motion::Up, 1)?, self.flags(r));
            self.button = None;
            via = r.name();
        }
        Ok(ExecOutcome::success(via, None))
    }
    fn release_all(&mut self) -> Result<()> {
        let mut result = self.release(&ActionCommand::ReleaseMouse).map(|_| ());
        for i in (0..self.keys.len()).rev() {
            result = result.and(self.key_up(i).map(|_| ()));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only_desktop_probe() -> Result<()> {
        let os = MacOsBackend::default();
        let permissions = os.check_permissions(false);
        assert_eq!(permissions.accessibility, permissions.tier0_ax_ready);
        let displays = os.displays()?;
        assert!(
            displays
                .iter()
                .all(|d| d.width_px > 0 && d.height_px > 0 && d.scale_factor > 0.)
        );
        let windows = match os.windows(None) {
            Ok(windows) => windows,
            Err(error) if error.is::<WindowServerUnavailable>() => {
                eprintln!("WindowServer unavailable, no window or AX tree data to validate");
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if permissions.accessibility && windows.iter().any(|w| w.is_target) {
            let tree = os.capture_tree(None, 16)?;
            assert!(tree.nodes.len() <= 16);
            assert!(tree.nodes.iter().all(|n| !n.secure || n.value.is_none()));
        }
        Ok(())
    }
}
