use super::{input, pure};
use ::windows::Win32::Foundation::{HWND, LPARAM, RECT};
use ::windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use ::windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumChildWindows, EnumWindows, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor,
    GetClassNameW, GetForegroundWindow, GetLayeredWindowAttributes, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, InternalGetWindowText, IsHungAppWindow, IsIconic,
    IsWindowVisible, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, MSG, PM_NOREMOVE, PeekMessageW,
    SW_RESTORE, SetForegroundWindow, ShowWindow, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};
use ::windows::core::{BOOL, Owned, PWSTR};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use sf_protocol::Rect;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub struct TopWindow {
    pub hwnd: HWND,
    pub pid: u32,
    pub owner: String,
    pub title: String,
    pub bounds: Rect,
    pub auxiliary: bool,
    pub minimized: bool,
}

unsafe extern "system" fn collect_window(window: HWND, found: LPARAM) -> BOOL {
    unsafe { (*(found.0 as *mut Vec<HWND>)).push(window) };
    true.into()
}

fn top_handles() -> Result<Vec<HWND>> {
    let mut found: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect_window), LPARAM(&raw mut found as isize)) }
        .context("cannot enumerate windows")?;
    Ok(found)
}

fn child_handles(parent: HWND) -> Vec<HWND> {
    let mut found: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(
            Some(parent),
            Some(collect_window),
            LPARAM(&raw mut found as isize),
        );
    }
    found
}

pub fn process_of(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

pub fn executable_name(pid: u32) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )
        .ok()?;
    }
    let path = String::from_utf16_lossy(path.get(..length as usize)?);
    Some(pure::process_name(&path).into())
}

pub fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(window, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
}

fn title_of(window: HWND) -> String {
    let mut buffer = [0u16; 1024];
    let length = unsafe { InternalGetWindowText(window, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
}

fn attribute<T: Default>(
    window: HWND,
    name: ::windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
) -> Option<T> {
    let mut value = T::default();
    unsafe { DwmGetWindowAttribute(window, name, (&raw mut value).cast(), size_of::<T>() as u32) }
        .ok()?;
    Some(value)
}

fn visible_bounds(window: HWND) -> Option<Rect> {
    let area = attribute::<RECT>(window, DWMWA_EXTENDED_FRAME_BOUNDS).or_else(|| {
        let mut area = RECT::default();
        unsafe { GetWindowRect(window, &mut area) }.ok()?;
        Some(area)
    })?;
    let width = area.right.saturating_sub(area.left);
    let height = area.bottom.saturating_sub(area.top);
    (width > 0 && height > 0).then(|| Rect::new(area.left, area.top, width as u32, height as u32))
}

fn is_fully_transparent(window: HWND) -> bool {
    let mut alpha = 255;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    unsafe { GetLayeredWindowAttributes(window, None, Some(&mut alpha), Some(&mut flags)) }.is_ok()
        && flags.0 & LWA_ALPHA.0 != 0
        && alpha == 0
}

struct Names(HashMap<u32, String>);

impl Names {
    fn of(&mut self, pid: u32) -> String {
        self.0
            .entry(pid)
            .or_insert_with(|| executable_name(pid).unwrap_or_default())
            .clone()
    }

    fn owner(&mut self, window: HWND) -> (u32, String) {
        let pid = process_of(window);
        let name = self.of(pid);
        if name.eq_ignore_ascii_case("ApplicationFrameHost")
            && let Some(hosted) = child_handles(window)
                .into_iter()
                .filter(|&child| class_name(child) == "Windows.UI.Core.CoreWindow")
                .map(process_of)
                .find(|&child| child != pid)
        {
            return (hosted, self.of(hosted));
        }
        (pid, name)
    }
}

fn describe(window: HWND, names: &mut Names) -> Option<TopWindow> {
    if !unsafe { IsWindowVisible(window) }.as_bool()
        || attribute::<u32>(window, DWMWA_CLOAKED).is_some_and(|cloaked| cloaked != 0)
        || matches!(class_name(window).as_str(), "Progman" | "WorkerW")
    {
        return None;
    }
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    let click_through = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
    if style & click_through == click_through
        || (style & WS_EX_LAYERED.0 != 0 && is_fully_transparent(window))
    {
        return None;
    }
    let bounds = visible_bounds(window)?;
    let (pid, owner) = names.owner(window);
    Some(TopWindow {
        hwnd: window,
        pid,
        owner,
        title: title_of(window),
        bounds,
        auxiliary: style & WS_EX_TOOLWINDOW.0 != 0 && style & WS_EX_APPWINDOW.0 == 0,
        minimized: unsafe { IsIconic(window) }.as_bool(),
    })
}

fn top_level() -> Result<Vec<TopWindow>> {
    let mut names = Names(HashMap::new());
    Ok(top_handles()?
        .into_iter()
        .filter_map(|window| describe(window, &mut names))
        .collect())
}

fn on_screen() -> Result<Vec<TopWindow>> {
    let mut windows = top_level()?;
    windows.retain(|window| !window.minimized);
    Ok(windows)
}

fn entry(window: &TopWindow, front: u32) -> Value {
    json!({
        "pid": window.pid,
        "owner_name": window.owner,
        "title": window.title,
        "bounds": window.bounds,
        "layer": i32::from(window.auxiliary),
        "is_target": window.pid == front,
        "is_own": false,
    })
}

pub fn list() -> Result<Vec<Value>> {
    let windows = on_screen()?;
    let foreground = unsafe { GetForegroundWindow() };
    let front = windows
        .iter()
        .find(|window| window.hwnd == foreground)
        .map_or_else(|| process_of(foreground), |window| window.pid);
    Ok(windows.iter().map(|window| entry(window, front)).collect())
}

pub fn probe() -> Result<Option<Value>> {
    let windows = on_screen()?;
    let apps: Vec<&TopWindow> = windows
        .iter()
        .filter(|window| !window.auxiliary && !window.owner.is_empty())
        .collect();
    let foreground = unsafe { GetForegroundWindow() };
    let front = apps
        .iter()
        .find(|window| window.hwnd == foreground)
        .or_else(|| apps.first());
    Ok(front.map(|front| {
        json!({
            "frontmost_pid": front.pid,
            "visible_count": apps.len(),
            "frontmost_bounds": front.bounds,
        })
    }))
}

pub fn find(pid: u32, title: &str) -> Result<TopWindow> {
    let mut windows = on_screen()?;
    windows.retain(|window| window.pid == pid);
    let best = windows
        .iter()
        .position(|window| !window.auxiliary && window.title == title)
        .or_else(|| windows.iter().position(|window| !window.auxiliary))
        .unwrap_or(0);
    (best < windows.len())
        .then(|| windows.swap_remove(best))
        .context("창을 더 이상 찾을 수 없어요")
}

fn is_front(window: HWND) -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        !foreground.is_invalid()
            && (foreground == window || GetAncestor(foreground, GA_ROOTOWNER) == window)
    }
}

fn became_front(window: HWND) -> bool {
    let deadline = Instant::now() + Duration::from_millis(250);
    while !is_front(window) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

fn raise_through_foreground_thread(window: HWND) {
    unsafe {
        let mut message = MSG::default();
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        let current = GetCurrentThreadId();
        let attached: Vec<u32> = [GetForegroundWindow(), window]
            .into_iter()
            .filter(|&other| !other.is_invalid() && !IsHungAppWindow(other).as_bool())
            .map(|other| GetWindowThreadProcessId(other, None))
            .filter(|&thread| {
                thread != 0
                    && thread != current
                    && AttachThreadInput(current, thread, true).as_bool()
            })
            .collect();
        let _ = BringWindowToTop(window);
        let _ = SetForegroundWindow(window);
        for thread in attached {
            let _ = AttachThreadInput(current, thread, false);
        }
    }
}

fn bring_to_front(window: HWND) -> bool {
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
    if became_front(window) {
        return true;
    }
    if input::claim_last_input().is_ok() {
        unsafe {
            let _ = SetForegroundWindow(window);
        }
        if became_front(window) {
            return true;
        }
    }
    raise_through_foreground_thread(window);
    became_front(window)
}

pub fn focus(app: &str) -> Result<bool> {
    Ok(top_level()?
        .iter()
        .filter(|window| !window.auxiliary)
        .filter_map(|window| {
            pure::match_rank(app, window.pid, &window.owner, &window.title)
                .map(|rank| (rank, window.hwnd))
        })
        .min_by_key(|&(rank, _)| rank)
        .is_some_and(|(_, window)| bring_to_front(window)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_match_the_shared_window_shape() -> Result<()> {
        let window = TopWindow {
            hwnd: HWND::default(),
            pid: 7,
            owner: "Code".into(),
            title: "main.rs".into(),
            bounds: Rect::new(-1920, 0, 800, 600),
            auxiliary: true,
            minimized: false,
        };
        let info: crate::WindowInfo = serde_json::from_value(entry(&window, 7))?;
        assert_eq!(
            (
                info.layer,
                info.is_target,
                info.owner_name.as_str(),
                info.bounds
            ),
            (1, true, "Code", window.bounds)
        );
        Ok(())
    }
}
