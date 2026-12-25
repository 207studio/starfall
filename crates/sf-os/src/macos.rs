use super::*;
use anyhow::{anyhow, bail};
use core_foundation::{
    array::CFArray,
    base::{CFType, CFTypeRef as Ref, TCFType},
    boolean::CFBoolean,
    data::CFData,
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
use sf_protocol::{Key, Platform};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::{c_char, c_void},
    ptr::null,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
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
    fn AXUIElementIsAttributeSettable(element: Ref, attribute: Ref, settable: *mut bool) -> i32;
    fn AXUIElementCopyElementAtPosition(application: Ref, x: f32, y: f32, element: *mut Ref)
    -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(value: Ref, kind: u32, dest: *mut c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFBundleCopyInfoDictionaryForURL(url: Ref) -> Ref;
    fn CFEqual(a: Ref, b: Ref) -> bool;
    fn CFPreferencesGetAppBooleanValue(
        key: Ref,
        application_id: Ref,
        key_exists_and_has_valid_format: *mut bool,
    ) -> bool;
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

type Id = *mut c_void;

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> Id;
    fn objc_autoreleasePoolPop(pool: Id);
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

macro_rules! msg {
    ($returns:ty, $receiver:expr, $selector:literal $(, $arg:expr => $kind:ty)*) => {{
        let send: unsafe extern "C" fn(Id, Id $(, $kind)*) -> $returns =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send($receiver, sel_registerName($selector.as_ptr()) $(, $arg)*)
    }};
}

struct AutoreleasePool(Id);

impl AutoreleasePool {
    fn new() -> Self {
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for AutoreleasePool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

const PASTE_SETTLE: Duration = Duration::from_millis(500);
const TEXT_TYPE: &str = "public.utf8-plain-text";
const PRIVACY_MARKERS: [&str; 2] = [
    "org.nspasteboard.TransientType",
    "org.nspasteboard.ConcealedType",
];

type ClipboardItem = Vec<(String, Vec<u8>)>;

trait Clipboard {
    fn change_count(&self) -> isize;
    fn items(&self) -> Vec<ClipboardItem>;
    fn clear(&self);
    fn write(&self, items: &[ClipboardItem]) -> Result<()>;
}

fn paste_via(
    clipboard: &impl Clipboard,
    text: &str,
    post: impl FnOnce() -> Result<()>,
    settle: impl FnOnce(),
) -> Result<()> {
    let saved = clipboard.items();
    let mut own = vec![(TEXT_TYPE.to_owned(), text.as_bytes().to_vec())];
    own.extend(PRIVACY_MARKERS.map(|marker| (marker.to_owned(), Vec::new())));
    clipboard.clear();
    let written = clipboard.write(&[own]);
    let ours = clipboard.change_count();
    let sent = written.and_then(|()| post()).map(|()| settle());
    if clipboard.change_count() == ours {
        clipboard.clear();
        clipboard.write(&saved)?;
    }
    sent
}

struct Pasteboard(Id);

impl Pasteboard {
    fn general() -> Result<Self> {
        let board = unsafe {
            msg!(
                Id,
                objc_getClass(c"NSPasteboard".as_ptr()),
                c"generalPasteboard"
            )
        };
        ensure!(!board.is_null(), "clipboard is unavailable");
        Ok(Self(board))
    }

    unsafe fn elements(array: Id) -> impl Iterator<Item = Id> {
        let count = if array.is_null() {
            0
        } else {
            unsafe { msg!(usize, array, c"count") }
        };
        (0..count).map(move |i| unsafe { msg!(Id, array, c"objectAtIndex:", i => usize) })
    }
}

impl Clipboard for Pasteboard {
    fn change_count(&self) -> isize {
        unsafe { msg!(isize, self.0, c"changeCount") }
    }

    fn items(&self) -> Vec<ClipboardItem> {
        let _pool = AutoreleasePool::new();
        unsafe {
            Self::elements(msg!(Id, self.0, c"pasteboardItems"))
                .map(|item| {
                    Self::elements(msg!(Id, item, c"types"))
                        .filter_map(|kind| {
                            let data = msg!(Id, item, c"dataForType:", kind => Id);
                            (!data.is_null()).then(|| {
                                let name = CFString::wrap_under_get_rule(kind.cast());
                                let data = CFData::wrap_under_get_rule(data.cast());
                                (name.to_string(), data.bytes().to_vec())
                            })
                        })
                        .collect()
                })
                .collect()
        }
    }

    fn clear(&self) {
        let _pool = AutoreleasePool::new();
        unsafe {
            msg!(isize, self.0, c"clearContents");
        }
    }

    fn write(&self, items: &[ClipboardItem]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let _pool = AutoreleasePool::new();
        let mut owned_items = Vec::new();
        for entry in items {
            let item = unsafe { msg!(Id, objc_getClass(c"NSPasteboardItem".as_ptr()), c"new") };
            let item = unsafe { owned(item.cast_const().cast()) }.context("clipboard item")?;
            for (kind, bytes) in entry {
                let kind = CFString::new(kind);
                let data = CFData::from_buffer(bytes);
                let stored = unsafe {
                    msg!(
                        bool,
                        item.as_CFTypeRef().cast_mut(),
                        c"setData:forType:",
                        data.as_CFTypeRef().cast_mut() => Id,
                        kind.as_CFTypeRef().cast_mut() => Id
                    )
                };
                ensure!(stored, "clipboard rejected an item type");
            }
            owned_items.push(item);
        }
        let array = CFArray::from_CFTypes(&owned_items);
        let written =
            unsafe { msg!(bool, self.0, c"writeObjects:", array.as_CFTypeRef().cast_mut() => Id) };
        ensure!(written, "clipboard write failed");
        Ok(())
    }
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

fn pid_path(pid: u32) -> Option<String> {
    let mut path = [0u8; 4096];
    let len = unsafe { proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    if len <= 0 {
        return None;
    }
    std::str::from_utf8(path.get(..len as usize)?)
        .ok()
        .map(str::to_owned)
}

fn app_bundle_stem(pid: u32) -> Option<String> {
    let path = pid_path(pid)?;
    let (app, _) = path.split_once(".app/")?;
    std::path::Path::new(app)
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
}

fn bundle_id(pid: u32) -> Option<String> {
    let path = pid_path(pid)?;
    let (app, _) = path.split_once(".app/")?;
    let url = CFURL::from_path(format!("{app}.app"), true)?;
    let info = unsafe { owned(CFBundleCopyInfoDictionaryForURL(url.as_CFTypeRef())) }?
        .downcast_into::<CFDictionary>()?;
    string(item(&info, "CFBundleIdentifier")?)
}

const APP_ALIASES: &[(&str, &str)] = &[
    ("계산기", "Calculator"),
    ("메모", "Notes"),
    ("사파리", "Safari"),
    ("터미널", "Terminal"),
    ("파인더", "Finder"),
    ("시스템 설정", "System Settings"),
    ("시스템 환경설정", "System Settings"),
    ("설정", "System Settings"),
    ("캘린더", "Calendar"),
    ("미리 알림", "Reminders"),
    ("메일", "Mail"),
    ("메시지", "Messages"),
    ("음악", "Music"),
    ("사진", "Photos"),
    ("미리보기", "Preview"),
    ("텍스트 편집기", "TextEdit"),
    ("활성 상태 보기", "Activity Monitor"),
    ("연락처", "Contacts"),
    ("지도", "Maps"),
    ("날씨", "Weather"),
    ("시계", "Clock"),
    ("단축어", "Shortcuts"),
    ("음성 메모", "Voice Memos"),
    ("도서", "Books"),
    ("팟캐스트", "Podcasts"),
    ("앱 스토어", "App Store"),
    ("크롬", "Google Chrome"),
    ("구글 크롬", "Google Chrome"),
    ("파이어폭스", "Firefox"),
    ("슬랙", "Slack"),
    ("카카오톡", "KakaoTalk"),
    ("노션", "Notion"),
    ("디스코드", "Discord"),
    ("스팟라이트", "Spotlight"),
    ("코드", "Visual Studio Code"),
    ("vscode", "Visual Studio Code"),
    ("vs code", "Visual Studio Code"),
];

fn canonical_app_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    APP_ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(trimmed))
        .map_or(trimmed, |(_, canonical)| *canonical)
}

fn find_installed_app(query: &str) -> Option<std::path::PathBuf> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let mut dirs = vec![
        std::path::PathBuf::from("/System/Applications"),
        std::path::PathBuf::from("/System/Applications/Utilities"),
        std::path::PathBuf::from("/Applications"),
    ];
    if let Some(home) = std::env::home_dir() {
        dirs.push(home.join("Applications"));
    }
    let mut partial = None;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("app") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = stem.to_ascii_lowercase();
            if lower == needle {
                return Some(path);
            }
            if partial.is_none() && (lower.contains(&needle) || needle.contains(&lower)) {
                partial = Some(path);
            }
        }
    }
    partial
}

const ENHANCED_AX_CACHE_LIMIT: usize = 128;

fn enhanced_ax_pids() -> &'static Mutex<HashSet<u32>> {
    static PIDS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    PIDS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn set_ax_bool(el: &Element, attr: &str, value: bool) -> bool {
    let val = if value {
        CFBoolean::true_value()
    } else {
        CFBoolean::false_value()
    };
    unsafe {
        AXUIElementSetAttributeValue(
            el.raw(),
            CFString::new(attr).as_CFTypeRef(),
            val.as_CFTypeRef(),
        ) == 0
    }
}

fn voiceover_on() -> bool {
    let mut exists = false;
    let enabled = unsafe {
        CFPreferencesGetAppBooleanValue(
            CFString::new("voiceOverOnOffKey").as_CFTypeRef(),
            CFString::new("com.apple.universalaccess").as_CFTypeRef(),
            &mut exists,
        )
    };
    exists && enabled
}

struct MacAxTarget<'a>(&'a Element);

impl AxFlagTarget for MacAxTarget<'_> {
    fn flag(&self, attr: &str) -> Option<bool> {
        self.0
            .get(attr)
            .ok()
            .and_then(|v| v.downcast_into::<CFBoolean>())
            .map(bool::from)
    }

    fn set_flag(&self, attr: &str, value: bool) -> bool {
        set_ax_bool(self.0, attr, value)
    }
}

fn mark_manual_ax_seen(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let mut seen = enhanced_ax_pids().lock().unwrap_or_else(|e| e.into_inner());
    if seen.contains(&pid) {
        return false;
    }
    if seen.len() >= ENHANCED_AX_CACHE_LIMIT {
        seen.clear();
    }
    seen.insert(pid)
}

fn launch_behind_macos(raw: &str) -> ExecOutcome {
    let trimmed = raw.trim();
    let canonical = canonical_app_name(trimmed);
    if let Ok(Some((pid, _, _))) = find_running_app(trimmed) {
        let mut out = ExecOutcome::success("open_app", None);
        out.observed.insert("app".into(), canonical.to_owned());
        out.observed.insert("pid".into(), pid.to_string());
        out.observed.insert("behind".into(), "true".into());
        return out;
    }
    let mut last_err = String::new();
    let mut launched = false;
    if trimmed.contains('.') && !trimmed.contains(char::is_whitespace) {
        match launch_app_cmd(&["-g", "-b", trimmed]) {
            Ok(()) => launched = true,
            Err(e) => last_err = e,
        }
    }
    if !launched {
        match launch_app_cmd(&["-g", "-a", trimmed]) {
            Ok(()) => launched = true,
            Err(e) => last_err = e,
        }
    }
    if !launched && !canonical.eq_ignore_ascii_case(trimmed) {
        match launch_app_cmd(&["-g", "-a", canonical]) {
            Ok(()) => launched = true,
            Err(e) => last_err = e,
        }
    }
    if !launched {
        let path = find_installed_app(canonical).or_else(|| find_installed_app(trimmed));
        if let Some(app_path) = path
            && let Some(path_str) = app_path.to_str()
        {
            match launch_app_cmd(&["-g", path_str]) {
                Ok(()) => launched = true,
                Err(e) => last_err = e,
            }
        }
    }
    if !launched {
        return ExecOutcome::refused(format!(
            "could not launch application behind {trimmed:?}: {last_err}"
        ));
    }
    let mut matched_pid = None;
    let deadline = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < deadline {
        if let Ok(Some((pid, _, _))) = find_running_app(trimmed) {
            matched_pid = Some(pid);
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut out = ExecOutcome::success("open_app", None);
    out.observed.insert("app".into(), canonical.to_owned());
    out.observed.insert("behind".into(), "true".into());
    if let Some(pid) = matched_pid {
        out.observed.insert("pid".into(), pid.to_string());
    }
    out
}

fn poll_until(timeout: Duration, interval: Duration, mut check: impl FnMut() -> bool) -> bool {
    if check() {
        return true;
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        std::thread::sleep(interval);
        if check() {
            return true;
        }
    }
    false
}

fn unminimize_and_raise(app: &Element) {
    let mut first_win: Option<Element> = None;
    if let Some(arr) = app
        .get("AXWindows")
        .ok()
        .and_then(|v| v.downcast_into::<CFArray>())
    {
        for raw in arr.iter() {
            let Some(win) = Element::from(unsafe { CFType::wrap_under_get_rule(*raw) }) else {
                continue;
            };
            if win.flag("AXMinimized", false) {
                let _ = set_ax_bool(&win, "AXMinimized", false);
            }
            if first_win.is_none() {
                first_win = Some(win);
            }
        }
    }
    if let Some(win) = app
        .get("AXFocusedWindow")
        .ok()
        .and_then(Element::from)
        .or_else(|| app.get("AXMainWindow").ok().and_then(Element::from))
        .or(first_win)
    {
        if win.flag("AXMinimized", false) {
            let _ = set_ax_bool(&win, "AXMinimized", false);
        }
        unsafe {
            AXUIElementPerformAction(win.raw(), CFString::new("AXRaise").as_CFTypeRef());
        }
    }
}

fn has_visible_layer0_window(pid: u32) -> bool {
    window_stack(Some("")).ok().is_some_and(|ws| {
        ws.iter()
            .any(|w| w.pid == pid && w.layer == 0 && w.bounds.area() > 0)
    })
}

fn is_primary_app_process(pid: u32) -> bool {
    match pid_path(pid) {
        Some(path) => match path.split_once(".app/") {
            Some((_, rest)) => !rest.contains(".app/"),
            None => true,
        },
        None => false,
    }
}

fn pid_has_ax_windows_or_hidden(pid: u32) -> bool {
    if !unsafe { AXIsProcessTrusted() } {
        return false;
    }
    let Some(app) =
        unsafe { owned(AXUIElementCreateApplication(pid as i32)) }.and_then(Element::from)
    else {
        return false;
    };
    if app.flag("AXHidden", false) {
        return true;
    }
    app.get("AXWindows")
        .ok()
        .and_then(|v| v.downcast_into::<CFArray>())
        .is_some_and(|arr| !arr.is_empty())
}

fn find_running_app(query: &str) -> Result<Option<(u32, String, bool)>> {
    let onscreen = window_stack(Some(query))?;
    if let Ok(w) = target(&onscreen)
        && w.layer == 0
        && w.bounds.area() > 0
    {
        return Ok(Some((w.pid, w.owner_name.clone(), true)));
    }
    let all = window_stack_with_options(
        Some(query),
        window::kCGWindowListOptionAll | window::kCGWindowListExcludeDesktopElements,
    )?;
    let trimmed = query.trim();
    let canonical = canonical_app_name(trimmed);
    let mut by_pid: Vec<(u32, String, bool)> = Vec::new();
    for w in all.into_iter().filter(|w| w.is_target && w.pid > 0) {
        if let Some(existing) = by_pid.iter_mut().find(|(pid, _, _)| *pid == w.pid) {
            if w.layer == 0 {
                existing.2 = true;
            }
        } else {
            by_pid.push((w.pid, w.owner_name, w.layer == 0));
        }
    }
    by_pid.sort_by_key(|(pid, owner, has_layer0)| {
        let exact = owner.eq_ignore_ascii_case(trimmed) || owner.eq_ignore_ascii_case(canonical);
        (!*has_layer0, !exact, !is_primary_app_process(*pid))
    });
    let picked = by_pid
        .into_iter()
        .find(|(pid, _, _)| is_primary_app_process(*pid) && pid_has_ax_windows_or_hidden(*pid));
    Ok(picked.map(|(pid, owner, _)| (pid, owner, false)))
}

fn activate_pid(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let ax_app = if unsafe { AXIsProcessTrusted() } {
        unsafe { owned(AXUIElementCreateApplication(pid as i32)) }.and_then(Element::from)
    } else {
        None
    };
    let mut was_hidden = false;
    if let Some(app) = &ax_app {
        was_hidden = app.flag("AXHidden", false);
        let _ = set_ax_bool(app, "AXHidden", false);
        let _ = set_ax_bool(app, "AXFrontmost", true);
        unminimize_and_raise(app);
    }
    if poll_until(Duration::from_millis(40), Duration::from_millis(10), || {
        focused_pid() == Some(pid)
    }) {
        if was_hidden && let Some(app) = &ax_app {
            unminimize_and_raise(app);
        }
        return true;
    }
    if let Some(bid) = bundle_id(pid) {
        let _ = std::process::Command::new("/usr/bin/open")
            .args(["-b", &bid])
            .status();
    } else if let Some(stem) = app_bundle_stem(pid) {
        let _ = std::process::Command::new("/usr/bin/open")
            .args(["-a", &stem])
            .status();
    }
    let focused = poll_until(
        Duration::from_millis(400),
        Duration::from_millis(20),
        || focused_pid() == Some(pid),
    );
    if focused && let Some(app) = &ax_app {
        unminimize_and_raise(app);
    }
    focused
}

fn launch_app_cmd(args: &[&str]) -> std::result::Result<(), String> {
    let out = std::process::Command::new("/usr/bin/open")
        .args(args)
        .output()
        .map_err(|e| format!("failed to run /usr/bin/open: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("open exited with {}", out.status)
        } else {
            stderr
        })
    }
}

fn names_an_app(raw: &str) -> bool {
    let name = raw.trim();
    !name.is_empty() && !name.starts_with('-') && !name.contains('/')
}

fn open_app_macos(raw: &str) -> ExecOutcome {
    let trimmed = raw.trim();
    let canonical = canonical_app_name(trimmed);

    if let Ok(Some((pid, _, onscreen))) = find_running_app(trimmed) {
        let _ = activate_pid(pid);
        let ready = onscreen
            || poll_until(
                Duration::from_millis(300),
                Duration::from_millis(20),
                || has_visible_layer0_window(pid),
            );
        if ready {
            let mut out = ExecOutcome::success("open_app", None);
            out.observed.insert("app".into(), canonical.to_owned());
            out.observed.insert("pid".into(), pid.to_string());
            return out;
        }
    }

    let mut last_err = String::new();
    let mut launched = false;

    if trimmed.contains('.') && !trimmed.contains(char::is_whitespace) {
        match launch_app_cmd(&["-b", trimmed]) {
            Ok(()) => launched = true,
            Err(e) => last_err = e,
        }
    }
    if !launched {
        match launch_app_cmd(&["-a", trimmed]) {
            Ok(()) => launched = true,
            Err(e) => last_err = e,
        }
    }
    if !launched && !canonical.eq_ignore_ascii_case(trimmed) {
        match launch_app_cmd(&["-a", canonical]) {
            Ok(()) => launched = true,
            Err(e) => last_err = e,
        }
    }
    if !launched {
        let path = find_installed_app(canonical).or_else(|| find_installed_app(trimmed));
        if let Some(app_path) = path
            && let Some(path_str) = app_path.to_str()
        {
            match launch_app_cmd(&[path_str]) {
                Ok(()) => launched = true,
                Err(e) => last_err = e,
            }
        }
    }
    if !launched {
        return ExecOutcome::refused(format!(
            "could not open application {trimmed:?}: {last_err}"
        ));
    }

    let matches_pid = |fp: u32| {
        app_bundle_stem(fp)
            .is_some_and(|s| s.eq_ignore_ascii_case(trimmed) || s.eq_ignore_ascii_case(canonical))
            || (trimmed.contains('.')
                && bundle_id(fp).is_some_and(|b| b.eq_ignore_ascii_case(trimmed)))
    };

    let mut matched_pid = None;
    let deadline = Instant::now() + Duration::from_millis(1200);
    loop {
        if let Ok(windows) = window_stack(Some(trimmed))
            && let Some(w) = windows
                .iter()
                .find(|w| w.is_target && w.layer == 0 && w.bounds.area() > 0)
        {
            matched_pid = Some(w.pid);
            let _ = activate_pid(w.pid);
            break;
        }
        if let Some(fp) = focused_pid()
            && matches_pid(fp)
            && has_visible_layer0_window(fp)
        {
            matched_pid = Some(fp);
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if matched_pid.is_none() {
        if let Ok(windows) = window_stack(Some(trimmed))
            && let Ok(w) = target(&windows)
        {
            matched_pid = Some(w.pid);
            let _ = activate_pid(w.pid);
        } else if let Some(fp) = focused_pid()
            && matches_pid(fp)
        {
            matched_pid = Some(fp);
        }
    }
    let mut out = ExecOutcome::success("open_app", None);
    out.observed.insert("app".into(), canonical.to_owned());
    if let Some(pid) = matched_pid {
        out.observed.insert("pid".into(), pid.to_string());
    }
    out
}

fn focus_app_macos(raw: &str) -> Result<ExecOutcome> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(ExecOutcome::refused("application name is empty"));
    }
    let Some((pid, owner, onscreen)) = find_running_app(trimmed)? else {
        return Ok(ExecOutcome::refused(format!(
            "application {trimmed:?} has no visible window; use open_app to launch it"
        )));
    };
    let focused = activate_pid(pid);
    let visible = onscreen
        || poll_until(
            Duration::from_millis(400),
            Duration::from_millis(20),
            || has_visible_layer0_window(pid),
        );
    if !visible && !focused {
        return Ok(ExecOutcome::refused(format!(
            "application {trimmed:?} has no visible window; use open_app to launch it"
        )));
    }
    let mut out = ExecOutcome::success("focus_app", None);
    out.observed.insert("app".into(), owner);
    out.observed.insert("pid".into(), pid.to_string());
    Ok(out)
}

fn open_url_macos(raw: &str) -> ExecOutcome {
    let Some(url) = OpenableUrl::parse(raw) else {
        return ExecOutcome::refused("only http, https and mailto addresses can be opened");
    };
    let url = url.as_str();
    match launch_app_cmd(&["--", url]) {
        Ok(()) => {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let mut out = ExecOutcome::success("open_url", None);
            out.observed.insert("url".into(), url.to_owned());
            out
        }
        Err(e) => ExecOutcome::refused(format!("could not open url {url:?}: {e}")),
    }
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

#[derive(Clone)]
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
    fn value_text(&self, key: &str) -> Option<String> {
        let v = self.get(key).ok()?;
        if let Some(s) = string(v.clone()) {
            return Some(s);
        }
        if let Some(n) = v.downcast_into::<CFNumber>() {
            return n
                .to_i64()
                .map(|i| i.to_string())
                .or_else(|| n.to_f64().map(|f| f.to_string()));
        }
        None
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
    fn node(&self, index: usize, children_count: u32, parent: Option<usize>, depth: u16) -> UiNode {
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
            ("AXWindow", Some("AXDialog")) | ("AXSheet" | "AXPopover", _) => UiRole::Dialog,
            ("AXWindow", _) => UiRole::Window,
            ("AXButton" | "AXPopUpButton" | "AXMenuButton", _) => UiRole::Button,
            ("AXTextField" | "AXSecureTextField", _) => UiRole::TextField,
            ("AXTextArea", _) => UiRole::TextArea,
            ("AXLink", _) => UiRole::Link,
            ("AXMenuItem" | "AXMenuBarItem", _) => UiRole::MenuItem,
            ("AXTab", _) => UiRole::Tab,
            ("AXCheckBox", _) => UiRole::CheckBox,
            ("AXRadioButton", _) => UiRole::RadioButton,
            ("AXComboBox", _) => UiRole::ComboBox,
            ("AXList" | "AXTable" | "AXOutline", _) => UiRole::List,
            ("AXRow" | "AXListItem", _) => UiRole::ListItem,
            ("AXStaticText", _) => UiRole::StaticText,
            ("AXImage", _) => UiRole::Image,
            ("AXGroup" | "AXRadioGroup" | "AXSplitGroup" | "AXTabGroup", _) => UiRole::Group,
            ("AXScrollArea", _) => UiRole::ScrollArea,
            ("AXToolbar", _) => UiRole::Toolbar,
            _ => UiRole::Unknown,
        };
        let name = ["AXTitle", "AXDescription", "AXPlaceholderValue", "AXHelp"]
            .iter()
            .filter_map(|k| self.text(k))
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        let value = if secure {
            None
        } else {
            self.value_text("AXValue")
        };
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
            parent,
            depth,
        }
    }
    fn is_settable(&self, key: &str) -> bool {
        let mut settable = false;
        unsafe {
            AXUIElementIsAttributeSettable(
                self.raw(),
                CFString::new(key).as_CFTypeRef(),
                &mut settable,
            ) == 0
                && settable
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
            TypeRef { text, .. } | PasteRef { text, .. } => {
                let _ = set("AXFocused", CFBoolean::true_value().as_CFTypeRef());
                let before = self.value_text("AXValue");
                if before.as_deref().is_some_and(|s| !s.is_empty())
                    && self.is_settable("AXSelectedText")
                {
                    let selected = self.value_text("AXSelectedText");
                    if set("AXSelectedText", CFString::new(text).as_CFTypeRef())
                        && (self.value_text("AXValue") != before
                            || selected.as_deref() == Some(text.as_str())
                            || (text.is_empty() && selected.as_deref().unwrap_or("").is_empty()))
                    {
                        return Some("AXValue");
                    }
                }
                set("AXValue", CFString::new(text).as_CFTypeRef()).then_some("AXValue")
            }
            _ => None,
        }
    }
}

fn all_windows_for_app(app: &Element) -> Vec<Element> {
    let mut windows: Vec<Element> = Vec::new();
    let mut push = |candidate: Element| {
        if !windows
            .iter()
            .any(|existing| unsafe { CFEqual(existing.raw(), candidate.raw()) })
        {
            windows.push(candidate);
        }
    };
    for attr in ["AXFocusedWindow", "AXMainWindow"] {
        if let Some(win) = app.get(attr).ok().and_then(Element::from) {
            push(win);
        }
    }
    if let Some(focused) = app.get("AXFocusedUIElement").ok().and_then(Element::from)
        && let Some(win) = focused.get("AXWindow").ok().and_then(Element::from)
    {
        push(win);
    }
    if let Some(arr) = app
        .get("AXWindows")
        .ok()
        .and_then(|v| v.downcast_into::<CFArray>())
    {
        for raw in arr.iter() {
            if let Some(win) = Element::from(unsafe { CFType::wrap_under_get_rule(*raw) }) {
                push(win);
            }
        }
    }
    windows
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
    if budget == 0 {
        return Ok(Vec::new());
    }
    let app = unsafe { owned(AXUIElementCreateApplication(pid.try_into()?)) }
        .and_then(Element::from)
        .context("AX application unavailable")?;
    let ax_target = MacAxTarget(&app);
    let _enhance_guard =
        AxEnhanceGuard::acquire(&ax_target, mark_manual_ax_seen(pid), voiceover_on());
    if _enhance_guard.enabled_now() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let roots = all_windows_for_app(&app);
    let root_clones: Vec<CFType> = if roots.len() > 1 {
        roots.iter().map(|e| e.0.clone()).collect()
    } else {
        Vec::new()
    };
    let mut pending: VecDeque<(Element, Option<usize>, u16)> = if roots.is_empty() {
        VecDeque::from([(app.clone(), None, 0)])
    } else {
        roots.into_iter().map(|e| (e, None, 0)).collect()
    };
    let mut result = Vec::new();
    while let Some((element, parent, depth)) = pending.pop_front() {
        let children = element
            .get("AXChildren")
            .ok()
            .and_then(|v| v.downcast_into::<CFArray>());
        let count = children.as_ref().map_or(0, |c| c.len() as u32);
        let my_idx = result.len();
        let node = element.node(my_idx + 1, count, parent, depth);
        if !node.secure
            && let Some(children) = children
        {
            let remaining = budget.saturating_sub(result.len() + pending.len() + 1);
            if remaining > 0 {
                let child_depth = depth.saturating_add(1);
                pending.extend(
                    children
                        .iter()
                        .filter_map(|r| Element::from(unsafe { CFType::wrap_under_get_rule(*r) }))
                        .filter(|child| {
                            !root_clones
                                .iter()
                                .any(|r| unsafe { CFEqual(r.as_CFTypeRef(), child.raw()) })
                        })
                        .take(remaining)
                        .map(|child| (child, Some(my_idx), child_depth)),
                );
            }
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
    window_stack_with_options(
        app,
        window::kCGWindowListOptionOnScreenOnly | window::kCGWindowListExcludeDesktopElements,
    )
}

fn window_stack_with_options(
    app: Option<&str>,
    options: window::CGWindowListOption,
) -> Result<Vec<WindowInfo>> {
    let list = window::copy_window_info(options, 0).ok_or(WindowServerUnavailable)?;
    let mut windows = Vec::new();
    let mut bundles = HashMap::new();
    let mut stems = HashMap::new();
    for raw in list.iter() {
        let d = unsafe { CFType::wrap_under_get_rule(*raw) }
            .downcast_into::<CFDictionary>()
            .context("invalid window entry")?;
        let number = |key| item(&d, key)?.downcast_into::<CFNumber>()?.to_i32();
        let pid = number("kCGWindowOwnerPID").context("missing window PID")? as u32;
        let layer = number("kCGWindowLayer").context("missing window layer")?;
        if options & window::kCGWindowListOptionOnScreenOnly != 0
            && item(&d, "kCGWindowAlpha")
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
        let is_target = app.is_some_and(|raw_name| {
            let name = raw_name.trim();
            if name.is_empty() {
                return false;
            }
            let canonical = canonical_app_name(name);
            name.eq_ignore_ascii_case(&owner_name)
                || canonical.eq_ignore_ascii_case(&owner_name)
                || name.parse::<u32>() == Ok(pid)
                || stems
                    .entry(pid)
                    .or_insert_with(|| app_bundle_stem(pid))
                    .as_deref()
                    .is_some_and(|stem| {
                        name.eq_ignore_ascii_case(stem) || canonical.eq_ignore_ascii_case(stem)
                    })
                || (name.contains('.')
                    && bundles
                        .entry(pid)
                        .or_insert_with(|| bundle_id(pid))
                        .as_deref()
                        .is_some_and(|id| name.eq_ignore_ascii_case(id)))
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

fn reveals_foreign_title(windows: &[WindowInfo]) -> bool {
    windows.iter().any(|w| {
        !w.is_own
            && w.layer == 0
            && w.bounds.area() > 0
            && !w.title.is_empty()
            && !["Dock", "Window Server"].contains(&w.owner_name.as_str())
    })
}

fn screen_recording_granted() -> bool {
    core_graphics::access::ScreenCaptureAccess.preflight()
        || window_stack(Some("")).is_ok_and(|windows| reveals_foreign_title(&windows))
}

#[derive(Default)]
pub struct MacOsBackend {
    seq: AtomicU64,
    inputs: Mutex<Inputs>,
    ax_lock: Mutex<()>,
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
        let screen_recording = screen_recording_granted();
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
        ensure!(
            unsafe { AXIsProcessTrusted() },
            "accessibility permission required"
        );
        let (w, nodes) = {
            let _ax = self.ax_lock.lock().unwrap_or_else(|e| e.into_inner());
            let windows = self.windows(app)?;
            match target(&windows) {
                Ok(w) => {
                    let nodes = walk(w.pid, limit(max_nodes))?
                        .into_iter()
                        .map(|(n, _)| n)
                        .collect();
                    (w.clone(), nodes)
                }
                Err(err) if app.is_some() => return Err(err),
                Err(_) => {
                    let main_d = display(CGDisplay::main().id);
                    let screen_rect = Rect::new(
                        main_d.origin_x,
                        main_d.origin_y,
                        main_d.width_pt as u32,
                        main_d.height_pt as u32,
                    );
                    if let Some(pid) = focused_pid() {
                        let nodes: Vec<UiNode> = walk(pid, limit(max_nodes))
                            .unwrap_or_default()
                            .into_iter()
                            .map(|(n, _)| n)
                            .collect();
                        let bounds = nodes
                            .first()
                            .filter(|n| n.bounds.area() > 0)
                            .map(|n| n.bounds)
                            .unwrap_or(screen_rect);
                        let owner_name =
                            app_bundle_stem(pid).unwrap_or_else(|| format!("pid-{pid}"));
                        let title = nodes.first().map(|n| n.name.clone()).unwrap_or_default();
                        (
                            WindowInfo {
                                pid,
                                owner_name,
                                title,
                                bounds,
                                layer: 0,
                                is_target: true,
                                is_own: pid == std::process::id(),
                            },
                            nodes,
                        )
                    } else {
                        (
                            WindowInfo {
                                pid: 0,
                                owner_name: "Desktop".into(),
                                title: "Desktop".into(),
                                bounds: screen_rect,
                                layer: 0,
                                is_target: true,
                                is_own: false,
                            },
                            Vec::new(),
                        )
                    }
                }
            }
        };
        let d = self
            .displays()?
            .into_iter()
            .find(|d| display_rect(d).contains(w.bounds.center()))
            .unwrap_or_else(|| display(CGDisplay::main().id));
        snapshot(
            &w,
            d,
            nodes,
            self.seq.fetch_add(1, Ordering::Relaxed) + 1,
            now(),
        )
    }
    fn capture_screen(&self, id: Option<u32>, ids: &[String]) -> Result<RawFrame> {
        ensure!(
            screen_recording_granted(),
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
        let cmd = keystrokes_for_secure_fields(cmd, node);
        let cmd = cmd.as_ref();
        match cmd {
            ActionCommand::OpenApp { app: target_name } if !names_an_app(target_name) => {
                return Ok(ExecOutcome::refused(format!(
                    "{target_name:?} is not an application name"
                )));
            }
            ActionCommand::OpenApp { app: target_name } if mode == InputMode::Background => {
                return Ok(launch_behind_macos(target_name));
            }
            ActionCommand::OpenApp { app: target_name } => return Ok(open_app_macos(target_name)),
            ActionCommand::FocusApp { .. } if mode == InputMode::Background => {
                return Ok(ExecOutcome::needs_front("focusing an app"));
            }
            ActionCommand::FocusApp { app: target_name } => return focus_app_macos(target_name),
            ActionCommand::OpenUrl { url } => return Ok(open_url_macos(url)),
            _ => {}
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

        let desktop_wide = mode == InputMode::Drive && app.is_none();
        let (pid, point) = {
            let _ax = self.ax_lock.lock().unwrap_or_else(|e| e.into_inner());
            let pid = if let Some(target_app) = app {
                let windows = self.windows(Some(target_app))?;
                target(&windows)?.pid
            } else if resolved.is_some() {
                tree.map(|t| t.app_pid)
                    .filter(|&p| p > 0)
                    .or_else(focused_pid)
                    .unwrap_or(0)
            } else {
                focused_pid()
                    .or_else(|| {
                        self.windows(None)
                            .ok()
                            .and_then(|ws| target(&ws).ok().map(|w| w.pid))
                    })
                    .unwrap_or(0)
            };
            if !desktop_wide {
                ensure!(pid > 0, "target application has no visible window");
                ensure!(tree.is_none_or(|t| t.app_pid == pid), "target PID changed");
            }

            let mut path = points(cmd, node);
            let mut live_element = None;
            if let Some((index, n)) = resolved {
                ensure!(pid > 0, "reference requires a running target application");
                let scan_limit = (index + 48).clamp(128, 1500);
                let walked = walk(pid, scan_limit)?;
                let matched = walked
                    .get(index)
                    .filter(|(live, _)| same_node(live, n))
                    .map(|_| index)
                    .or_else(|| {
                        let mut hits = walked
                            .iter()
                            .enumerate()
                            .filter(|(_, (live, _))| matches_node_relaxed(live, n));
                        let first = hits.next().map(|(i, _)| i)?;
                        hits.next().is_none().then_some(first)
                    });
                let Some(pos) = matched else {
                    return Ok(ExecOutcome::refused(
                        "stale UI reference; re-observe the updated window or use coordinates",
                    ));
                };
                let (live, element) = walked
                    .into_iter()
                    .nth(pos)
                    .context("missing live element")?;
                if mode == InputMode::Background
                    && let Some(via) = element.action(cmd)
                {
                    return Ok(ExecOutcome::success(via, path.last().copied()));
                }
                if live.bounds.area() > 0 {
                    path = vec![live.bounds.center()];
                } else if let Some(via) = element.action(cmd) {
                    return Ok(ExecOutcome::success(via, None));
                } else {
                    return Ok(ExecOutcome::refused("reference has no clickable bounds"));
                }
                live_element = Some(element);
            }
            if mode == InputMode::Background
                && matches!(
                    cmd,
                    ActionCommand::Paste { .. } | ActionCommand::PasteRef { .. }
                )
            {
                return Ok(ExecOutcome::needs_front("clipboard paste"));
            }
            if matches!(cmd, ActionCommand::HoldMouse { .. }) {
                path.push(if mode == InputMode::Background {
                    let fallback_center = self
                        .windows(app)
                        .ok()
                        .and_then(|ws| target(&ws).ok().map(|w| w.bounds.center()))
                        .unwrap_or(Point { x: 0, y: 0 });
                    inputs
                        .pointer
                        .filter(|(owner, _)| *owner == pid)
                        .map(|(_, p)| p)
                        .unwrap_or(fallback_center)
                } else {
                    cursor()?
                });
            }
            if mode == InputMode::Drive {
                let stack = self.windows(None)?;
                if desktop_wide {
                    if resolved.is_some() && pid > 0 && focused_pid() != Some(pid) {
                        let _ = activate_pid(pid);
                    }
                    let displays = self.displays()?;
                    for &p in &path {
                        if let Some(out) = blocked_desktop_wide(&displays, &stack, p) {
                            return Ok(out);
                        }
                    }
                    if let Some(element) = &live_element
                        && let Some(&p) = path.last()
                        && blocked(&stack, pid, p).is_some()
                        && let Some(via) = element.action(cmd)
                    {
                        return Ok(ExecOutcome::success(via, Some(p)));
                    }
                } else {
                    if focused_pid() != Some(pid) {
                        let _ = activate_pid(pid);
                    }
                    let stack = self.windows(None)?;
                    for &p in &path {
                        if let Some(out) = blocked(&stack, pid, p) {
                            if let Some(element) = &live_element
                                && let Some(via) = element.action(cmd)
                            {
                                return Ok(ExecOutcome::success(via, Some(p)));
                            }
                            return Ok(out);
                        }
                    }
                    if (path.is_empty()
                        || matches!(
                            cmd,
                            ActionCommand::TypeRef { .. } | ActionCommand::PasteRef { .. }
                        ))
                        && focused_pid() != Some(pid)
                    {
                        return Ok(ExecOutcome::refused("keyboard target is not frontmost"));
                    }
                }
                if let ActionCommand::TypeRef { text, .. } = cmd
                    && is_non_ascii_text(text)
                    && let Some(element) = &live_element
                    && let Some(via) = element.action(cmd)
                {
                    return Ok(ExecOutcome::success(via, path.last().copied()));
                }
            }
            (pid, path.last().copied())
        };
        let route = Route {
            pid: pid.try_into()?,
            background: mode == InputMode::Background,
        };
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
    fn window_positions_are_known(&self) -> bool {
        true
    }
    fn keyboard_focus(&self) -> Result<WindowInfo> {
        let pid = focused_pid().context("keyboard focus is unavailable")?;
        window_stack(None)?
            .into_iter()
            .filter(|w| w.pid == pid && w.bounds.area() > 0)
            .min_by_key(|w| w.layer != 0)
            .context("keyboard focus owner has no visible window")
    }
    fn cursor_point(&self) -> Result<Point> {
        cursor()
    }
    fn fast_window_probe(&self, _target_app: Option<&str>) -> Option<WindowProbe> {
        let windows = window_stack(Some("")).ok()?;
        let mut visible = windows
            .iter()
            .filter(|w| w.layer == 0 && w.bounds.area() > 0 && !w.owner_name.is_empty());
        let front = visible.next()?;
        let visible_count = 1 + visible.count();
        Some(WindowProbe {
            frontmost_pid: front.pid,
            visible_count,
            frontmost_bounds: front.bounds,
        })
    }
    fn inspect_point(
        &self,
        point: Point,
        target_app: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        if !unsafe { AXIsProcessTrusted() } {
            return None;
        }
        let _ax = self.ax_lock.lock().unwrap_or_else(|e| e.into_inner());
        let pid = if let Some(app_name) = target_app {
            let windows = window_stack(Some(app_name)).ok()?;
            target(&windows).ok()?.pid
        } else {
            focused_pid().or_else(|| {
                window_stack(Some("")).ok().and_then(|ws| {
                    ws.into_iter()
                        .find(|w| w.layer == 0 && w.bounds.area() > 0 && !w.owner_name.is_empty())
                        .map(|w| w.pid)
                })
            })?
        };
        if pid == 0 {
            return None;
        }
        if app_bundle_stem(pid)
            .as_deref()
            .is_some_and(|s| excluded(s, &[]))
            || bundle_id(pid).as_deref().is_some_and(|s| excluded(s, &[]))
        {
            return None;
        }
        let app = unsafe { owned(AXUIElementCreateApplication(pid.try_into().ok()?)) }
            .and_then(Element::from)?;
        let ax_target = MacAxTarget(&app);
        let _enhance_guard =
            AxEnhanceGuard::acquire(&ax_target, mark_manual_ax_seen(pid), voiceover_on());
        if _enhance_guard.enabled_now() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut raw = null();
        let status = unsafe {
            AXUIElementCopyElementAtPosition(app.raw(), point.x as f32, point.y as f32, &mut raw)
        };
        if status != 0 {
            return None;
        }
        let element = unsafe { owned(raw) }.and_then(Element::from)?;
        Some(sanitized_inspect_summary(element.node(0, 0, None, 0)))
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

fn key_code(name: &str) -> Result<u16> {
    use core_graphics::event::KeyCode as K;
    let code = Key::parse(name).and_then(|key| match key.on(Platform::MacOs) {
        Key::Command | Key::Super => Some(K::COMMAND),
        Key::Shift => Some(K::SHIFT),
        Key::Alt => Some(K::OPTION),
        Key::Control => Some(K::CONTROL),
        Key::Enter => Some(K::RETURN),
        Key::KeypadEnter => Some(76),
        Key::Tab => Some(K::TAB),
        Key::Space => Some(K::SPACE),
        Key::Backspace => Some(K::DELETE),
        Key::Escape => Some(K::ESCAPE),
        Key::Left => Some(K::LEFT_ARROW),
        Key::Right => Some(K::RIGHT_ARROW),
        Key::Up => Some(K::UP_ARROW),
        Key::Down => Some(K::DOWN_ARROW),
        Key::Delete => Some(K::FORWARD_DELETE),
        Key::Clear => Some(71),
        Key::Home => Some(K::HOME),
        Key::End => Some(K::END),
        Key::PageUp => Some(K::PAGE_UP),
        Key::PageDown => Some(K::PAGE_DOWN),
        Key::F(n) => [
            K::F1,
            K::F2,
            K::F3,
            K::F4,
            K::F5,
            K::F6,
            K::F7,
            K::F8,
            K::F9,
            K::F10,
            K::F11,
            K::F12,
        ]
        .get(usize::from(n).wrapping_sub(1))
        .copied(),
        Key::KeypadEqual => Some(K::ANSI_EQUAL),
        Key::KeypadSubtract => Some(K::ANSI_MINUS),
        Key::KeypadAdd => Some(69),
        Key::KeypadMultiply => Some(67),
        Key::KeypadDivide => Some(75),
        Key::KeypadDigit(n) => [82, 83, 84, 85, 86, 87, 88, 89, 91, 92]
            .get(usize::from(n))
            .copied(),
        Key::Char(c) => ascii_key_code(c)
            .filter(|&(_, flags)| flags == 0)
            .map(|(code, _)| code),
        Key::Function | Key::Insert | Key::CapsLock | Key::PrintScreen | Key::Menu => None,
    });
    code.with_context(|| format!("unknown key: {name}"))
}

fn ascii_key_code(ch: char) -> Option<(u16, u64)> {
    use core_graphics::event::{CGEventFlags as Flags, KeyCode as K};
    let shift = Flags::CGEventFlagShift.bits();
    let (code, shifted) = match ch {
        'a' => (K::ANSI_A, false),
        'A' => (K::ANSI_A, true),
        'b' => (K::ANSI_B, false),
        'B' => (K::ANSI_B, true),
        'c' => (K::ANSI_C, false),
        'C' => (K::ANSI_C, true),
        'd' => (K::ANSI_D, false),
        'D' => (K::ANSI_D, true),
        'e' => (K::ANSI_E, false),
        'E' => (K::ANSI_E, true),
        'f' => (K::ANSI_F, false),
        'F' => (K::ANSI_F, true),
        'g' => (K::ANSI_G, false),
        'G' => (K::ANSI_G, true),
        'h' => (K::ANSI_H, false),
        'H' => (K::ANSI_H, true),
        'i' => (K::ANSI_I, false),
        'I' => (K::ANSI_I, true),
        'j' => (K::ANSI_J, false),
        'J' => (K::ANSI_J, true),
        'k' => (K::ANSI_K, false),
        'K' => (K::ANSI_K, true),
        'l' => (K::ANSI_L, false),
        'L' => (K::ANSI_L, true),
        'm' => (K::ANSI_M, false),
        'M' => (K::ANSI_M, true),
        'n' => (K::ANSI_N, false),
        'N' => (K::ANSI_N, true),
        'o' => (K::ANSI_O, false),
        'O' => (K::ANSI_O, true),
        'p' => (K::ANSI_P, false),
        'P' => (K::ANSI_P, true),
        'q' => (K::ANSI_Q, false),
        'Q' => (K::ANSI_Q, true),
        'r' => (K::ANSI_R, false),
        'R' => (K::ANSI_R, true),
        's' => (K::ANSI_S, false),
        'S' => (K::ANSI_S, true),
        't' => (K::ANSI_T, false),
        'T' => (K::ANSI_T, true),
        'u' => (K::ANSI_U, false),
        'U' => (K::ANSI_U, true),
        'v' => (K::ANSI_V, false),
        'V' => (K::ANSI_V, true),
        'w' => (K::ANSI_W, false),
        'W' => (K::ANSI_W, true),
        'x' => (K::ANSI_X, false),
        'X' => (K::ANSI_X, true),
        'y' => (K::ANSI_Y, false),
        'Y' => (K::ANSI_Y, true),
        'z' => (K::ANSI_Z, false),
        'Z' => (K::ANSI_Z, true),
        '0' => (K::ANSI_0, false),
        ')' => (K::ANSI_0, true),
        '1' => (K::ANSI_1, false),
        '!' => (K::ANSI_1, true),
        '2' => (K::ANSI_2, false),
        '@' => (K::ANSI_2, true),
        '3' => (K::ANSI_3, false),
        '#' => (K::ANSI_3, true),
        '4' => (K::ANSI_4, false),
        '$' => (K::ANSI_4, true),
        '5' => (K::ANSI_5, false),
        '%' => (K::ANSI_5, true),
        '6' => (K::ANSI_6, false),
        '^' => (K::ANSI_6, true),
        '7' => (K::ANSI_7, false),
        '&' => (K::ANSI_7, true),
        '8' => (K::ANSI_8, false),
        '9' => (K::ANSI_9, false),
        '(' => (K::ANSI_9, true),
        '*' => (67, false),
        '+' => (69, false),
        '-' => (K::ANSI_MINUS, false),
        '_' => (K::ANSI_MINUS, true),
        '=' => (K::ANSI_EQUAL, false),
        '/' => (K::ANSI_SLASH, false),
        '?' => (K::ANSI_SLASH, true),
        '.' => (K::ANSI_PERIOD, false),
        '>' => (K::ANSI_PERIOD, true),
        ',' => (K::ANSI_COMMA, false),
        '<' => (K::ANSI_COMMA, true),
        ';' => (K::ANSI_SEMICOLON, false),
        ':' => (K::ANSI_SEMICOLON, true),
        '\'' => (K::ANSI_QUOTE, false),
        '"' => (K::ANSI_QUOTE, true),
        '[' => (K::ANSI_LEFT_BRACKET, false),
        '{' => (K::ANSI_LEFT_BRACKET, true),
        ']' => (K::ANSI_RIGHT_BRACKET, false),
        '}' => (K::ANSI_RIGHT_BRACKET, true),
        '\\' => (K::ANSI_BACKSLASH, false),
        '|' => (K::ANSI_BACKSLASH, true),
        '`' => (K::ANSI_GRAVE, false),
        '~' => (K::ANSI_GRAVE, true),
        ' ' => (K::SPACE, false),
        '\n' | '\r' => (K::RETURN, false),
        '\t' => (K::TAB, false),
        _ => return None,
    };
    Some((code, if shifted { shift } else { 0 }))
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
            Paste { text } | PasteRef { text, .. } => {
                ensure!(!r.background, "paste needs drive mode");
                if matches!(cmd, PasteRef { .. }) {
                    click(MouseButton::Left, 1)?;
                    std::thread::sleep(Duration::from_millis(10));
                }
                let chord = Press {
                    keys: vec!["cmd".into(), "v".into()],
                };
                paste_via(
                    &Pasteboard::general()?,
                    text,
                    || self.dispatch(&chord, r, None),
                    || std::thread::sleep(PASTE_SETTLE),
                )?;
            }
            Type { text } | TypeRef { text, .. } => {
                if matches!(cmd, TypeRef { .. }) {
                    click(MouseButton::Left, 1)?;
                    if !r.background {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                for segment in chunk_type_segments(text, 16) {
                    match segment {
                        TypeSegment::Control(ch) => {
                            let (code, char_flags) = ascii_key_code(ch).unwrap_or((0, 0));
                            let plan = unicode_key_flags(ch, flags, char_flags);
                            let down = keyboard(code, true)?;
                            let up = keyboard(code, false)?;
                            r.post(&down, plan.down_flags);
                            r.post(&up, plan.up_flags);
                            if !r.background {
                                std::thread::sleep(Duration::from_millis(2));
                            }
                        }
                        TypeSegment::SingleAscii(ch) => {
                            let (code, char_flags) = ascii_key_code(ch).unwrap_or((0, 0));
                            let plan = unicode_key_flags(ch, flags, char_flags);
                            let mut buf = [0u16; 2];
                            let units = ch.encode_utf16(&mut buf);
                            let down = keyboard(code, true)?;
                            let up = keyboard(code, false)?;
                            if plan.unicode_on_down {
                                unsafe {
                                    CGEventKeyboardSetUnicodeString(
                                        down.as_CFTypeRef(),
                                        units.len(),
                                        units.as_ptr(),
                                    );
                                }
                            }
                            if plan.unicode_on_up {
                                unsafe {
                                    CGEventKeyboardSetUnicodeString(
                                        up.as_CFTypeRef(),
                                        units.len(),
                                        units.as_ptr(),
                                    );
                                }
                            }
                            r.post(&down, plan.down_flags);
                            if !r.background {
                                std::thread::sleep(Duration::from_millis(1));
                            }
                            r.post(&up, plan.up_flags);
                            if !r.background {
                                std::thread::sleep(Duration::from_millis(2));
                            }
                        }
                        TypeSegment::UnicodeChunk(units) => {
                            let down = keyboard(0, true)?;
                            let up = keyboard(0, false)?;
                            unsafe {
                                CGEventKeyboardSetUnicodeString(
                                    down.as_CFTypeRef(),
                                    units.len(),
                                    units.as_ptr(),
                                );
                            }
                            r.post(&down, 0);
                            r.post(&up, 0);
                            if !r.background {
                                std::thread::sleep(Duration::from_millis(2));
                            }
                        }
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
                if !r.background {
                    r.post(&mouse(p, MouseButton::Left, Motion::Move, 0)?, flags);
                }
                let event = unsafe {
                    owned(CGEventCreateScrollWheelEvent2(
                        null(),
                        0,
                        2,
                        *dy,
                        dx.saturating_neg(),
                        0,
                    ))
                }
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
    fn open_app_and_open_url_refuse_paths_options_and_other_schemes() -> Result<()> {
        for name in ["/home/u/x.sh", "../x.app", "-aTerminal", " --args", ""] {
            assert!(!names_an_app(name), "{name:?}");
            let out = MacOsBackend::new().execute(
                &ActionCommand::OpenApp { app: name.into() },
                InputMode::Drive,
                None,
                None,
            )?;
            assert!(!out.ok && out.via == "blocked", "{name:?}");
        }
        for name in ["Safari", "com.apple.Safari", "Visual Studio Code"] {
            assert!(names_an_app(name), "{name:?}");
        }
        for url in ["file:///etc/hosts", "-aTerminal", "x-custom://y", "/bin/ls"] {
            let out = open_url_macos(url);
            assert!(!out.ok && out.via == "blocked", "{url:?}");
        }
        Ok(())
    }

    #[test]
    fn named_keys_keep_their_virtual_keycodes() {
        for (name, code) in [
            ("cmd", 55),
            ("META", 55),
            ("shift", 56),
            ("option", 58),
            ("ctrl", 59),
            ("Return", 36),
            ("kp_enter", 76),
            ("space", 49),
            (" ", 49),
            ("backspace", 51),
            ("del", 117),
            ("kp_clear", 71),
            ("pagedown", 121),
            ("f1", 122),
            ("f12", 111),
            ("a", 0),
            ("A", 0),
            ("9", 25),
            ("=", 24),
            ("kp_equal", 24),
            ("minus", 27),
            ("kp_sub", 27),
            ("+", 69),
            ("kp_add", 69),
            ("*", 67),
            ("multiply", 67),
            ("divide", 75),
            ("numpad8", 91),
            ("[", 33),
            ("`", 50),
        ] {
            assert_eq!(key_code(name).ok(), Some(code), "{name:?}");
        }
        for name in ["f13", "fn", "insert", "_", "!", "hyper", ""] {
            assert!(key_code(name).is_err(), "{name:?}");
        }
    }

    #[derive(Default)]
    struct FakeClipboard {
        count: std::cell::Cell<isize>,
        items: std::cell::RefCell<Vec<ClipboardItem>>,
        reject_text: bool,
    }

    impl FakeClipboard {
        fn holding(items: Vec<ClipboardItem>) -> Self {
            Self {
                items: items.into(),
                ..Self::default()
            }
        }
    }

    impl Clipboard for FakeClipboard {
        fn change_count(&self) -> isize {
            self.count.get()
        }
        fn items(&self) -> Vec<ClipboardItem> {
            self.items.borrow().clone()
        }
        fn clear(&self) {
            self.count.set(self.count.get() + 1);
            self.items.borrow_mut().clear();
        }
        fn write(&self, items: &[ClipboardItem]) -> Result<()> {
            let ours = items
                .iter()
                .flatten()
                .any(|(kind, _)| kind == PRIVACY_MARKERS[0]);
            ensure!(!(self.reject_text && ours), "rejected");
            self.items.borrow_mut().extend_from_slice(items);
            Ok(())
        }
    }

    fn user_items() -> Vec<ClipboardItem> {
        vec![
            vec![
                (TEXT_TYPE.into(), b"kept".to_vec()),
                ("public.html".into(), b"<b>kept</b>".to_vec()),
            ],
            vec![("public.png".into(), vec![1, 2, 3])],
        ]
    }

    #[test]
    fn paste_offers_private_text_then_restores_every_saved_item() -> Result<()> {
        let clipboard = FakeClipboard::holding(user_items());
        let mut offered = Vec::new();
        let mut settled = false;
        paste_via(
            &clipboard,
            "붙여넣기 🚀",
            || {
                offered = clipboard.items();
                Ok(())
            },
            || settled = true,
        )?;
        assert!(settled);
        assert_eq!(offered.len(), 1);
        assert_eq!(
            offered[0][0],
            (TEXT_TYPE.to_owned(), "붙여넣기 🚀".as_bytes().to_vec())
        );
        for marker in PRIVACY_MARKERS {
            assert!(
                offered[0].iter().any(|(kind, _)| kind == marker),
                "{marker}"
            );
        }
        assert_eq!(clipboard.items(), user_items());
        Ok(())
    }

    #[test]
    fn paste_never_overwrites_something_copied_in_between() -> Result<()> {
        let clipboard = FakeClipboard::holding(user_items());
        let newer = vec![vec![(TEXT_TYPE.to_owned(), b"newer".to_vec())]];
        paste_via(
            &clipboard,
            "ours",
            || Ok(()),
            || {
                clipboard.clear();
                let _ = clipboard.write(&newer);
            },
        )?;
        assert_eq!(clipboard.items(), newer);
        Ok(())
    }

    #[test]
    fn paste_restores_the_clipboard_when_it_fails() {
        let clipboard = FakeClipboard::holding(user_items());
        let mut settled = false;
        let failed = paste_via(
            &clipboard,
            "ours",
            || bail!("no key event"),
            || settled = true,
        );
        assert!(failed.is_err() && !settled);
        assert_eq!(clipboard.items(), user_items());

        let rejecting = FakeClipboard {
            reject_text: true,
            ..FakeClipboard::holding(user_items())
        };
        let mut posted = false;
        let failed = paste_via(
            &rejecting,
            "ours",
            || {
                posted = true;
                Ok(())
            },
            || {},
        );
        assert!(failed.is_err() && !posted);
        assert_eq!(rejecting.items(), user_items());
    }

    #[test]
    fn private_pasteboard_round_trips_items_and_types() -> Result<()> {
        let board = unsafe {
            msg!(
                Id,
                objc_getClass(c"NSPasteboard".as_ptr()),
                c"pasteboardWithUniqueName"
            )
        };
        if board.is_null() {
            return Ok(());
        }
        let board = Pasteboard(board);
        board.clear();
        board.write(&user_items())?;
        let before = board.change_count();
        let saved = board.items();
        for (saved, wanted) in saved.iter().zip(user_items()) {
            for entry in wanted {
                assert!(saved.contains(&entry), "{}", entry.0);
            }
        }
        assert_eq!(saved.len(), 2);
        paste_via(&board, "temporary", || Ok(()), || {})?;
        assert!(board.change_count() > before);
        assert_eq!(board.items(), saved);
        unsafe {
            msg!((), board.0, c"releaseGlobally");
        }
        Ok(())
    }

    #[test]
    fn only_a_normal_foreign_window_title_proves_screen_recording() {
        let window = |owner: &str, title: &str, layer, is_own| WindowInfo {
            pid: 9,
            owner_name: owner.into(),
            title: title.into(),
            bounds: Rect::new(0, 0, 100, 100),
            layer,
            is_target: false,
            is_own,
        };
        assert!(reveals_foreign_title(&[window("Notes", "Draft", 0, false)]));
        assert!(!reveals_foreign_title(&[
            window("Notes", "", 0, false),
            window("Starfall", "Starfall", 0, true),
            window("Dock", "Dock", 0, false),
            window("Window Server", "Menubar", 24, false),
            window("Control Center", "Clock", 25, false),
        ]));
    }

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
        if windows
            .iter()
            .any(|w| w.layer == 0 && w.bounds.area() > 0 && !w.owner_name.is_empty())
        {
            let probe = os
                .fast_window_probe(None)
                .expect("expected fast_window_probe when layer-0 windows exist");
            assert!(probe.frontmost_pid > 0);
            assert!(probe.visible_count >= 1);
            assert!(probe.frontmost_bounds.area() > 0);
        }
        if permissions.accessibility && windows.iter().any(|w| w.is_target) {
            let tree = os.capture_tree(None, 16)?;
            assert!(tree.nodes.len() <= 16);
            assert!(tree.nodes.iter().all(|n| !n.secure || n.value.is_none()));
            if let Some(w) = windows.iter().find(|w| w.is_target && w.bounds.area() > 0)
                && let Some(info) = os.inspect_point(w.bounds.center(), None)
            {
                assert!(info.contains_key("role"));
                assert!(info.contains_key("bounds"));
                assert!(
                    info.get("secure").map(String::as_str) != Some("true")
                        || !info.contains_key("value")
                );
            }
        }
        Ok(())
    }
}
