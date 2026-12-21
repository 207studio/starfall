use ::windows::Win32::Foundation::{LPARAM, POINT, RECT};
use ::windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW,
    HBITMAP, HDC, HMONITOR, MONITORINFO, ReleaseDC, SRCCOPY, SelectObject,
};
use ::windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
};
use ::windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, MONITORINFOF_PRIMARY};
use ::windows::core::BOOL;
use anyhow::{Context, Result, ensure};
use sf_protocol::{DisplayInfo, Point};
use std::sync::Once;

pub fn become_dpi_aware() {
    static PROCESS: Once = Once::new();
    unsafe {
        PROCESS.call_once(|| {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        });
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn is_dpi_aware() -> bool {
    unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
        .as_bool()
    }
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    found: LPARAM,
) -> BOOL {
    unsafe { (*(found.0 as *mut Vec<HMONITOR>)).push(monitor) };
    true.into()
}

pub fn displays() -> Result<Vec<DisplayInfo>> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&raw mut handles as isize),
        )
    }
    .ok()
    .context("cannot enumerate monitors")?;
    let mut monitors: Vec<(bool, RECT)> = handles
        .into_iter()
        .filter_map(|monitor| {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            unsafe { GetMonitorInfoW(monitor, &mut info) }
                .as_bool()
                .then_some((info.dwFlags & MONITORINFOF_PRIMARY != 0, info.rcMonitor))
        })
        .collect();
    ensure!(!monitors.is_empty(), "no active monitor");
    monitors.sort_by_key(|&(primary, area)| (!primary, area.left, area.top));
    Ok(monitors
        .into_iter()
        .zip(0..)
        .map(|((_, area), id)| {
            let (width, height) = (
                area.right.saturating_sub(area.left).max(0) as u32,
                area.bottom.saturating_sub(area.top).max(0) as u32,
            );
            DisplayInfo {
                id,
                width_px: width,
                height_px: height,
                width_pt: width as f32,
                height_pt: height as f32,
                scale_factor: 1.0,
                origin_x: area.left,
                origin_y: area.top,
            }
        })
        .collect())
}

pub fn cursor() -> Result<Point> {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.context("cannot read the cursor position")?;
    Ok(Point { x: at.x, y: at.y })
}

struct Surface {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.memory);
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            ReleaseDC(None, self.screen);
        }
    }
}

fn copy_screen(x: i32, y: i32, width: u32, height: u32) -> Result<Vec<u8>> {
    let length = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|&length| length > 0 && length <= i32::MAX as usize)
        .context("invalid capture size")?;
    let (width, height) = (width as i32, height as i32);
    unsafe {
        let screen = GetDC(None);
        ensure!(!screen.is_invalid(), "cannot open the screen");
        let mut surface = Surface {
            screen,
            memory: CreateCompatibleDC(Some(screen)),
            bitmap: HBITMAP::default(),
        };
        ensure!(
            !surface.memory.is_invalid(),
            "cannot create capture context"
        );
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        surface.bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .context("cannot allocate capture bitmap")?;
        ensure!(!bits.is_null(), "cannot allocate capture bitmap");
        let previous = SelectObject(surface.memory, surface.bitmap.into());
        let copied = BitBlt(
            surface.memory,
            0,
            0,
            width,
            height,
            Some(screen),
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        );
        let _ = GdiFlush();
        let pixels =
            copied.map(|()| std::slice::from_raw_parts(bits.cast::<u8>(), length).to_vec());
        SelectObject(surface.memory, previous);
        pixels.context("screen capture failed")
    }
}

pub fn capture(display: &DisplayInfo) -> Result<Vec<u8>> {
    let mut pixels = copy_screen(
        display.origin_x,
        display.origin_y,
        display.width_px,
        display.height_px,
    )?;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    Ok(pixels)
}

pub fn can_capture() -> bool {
    copy_screen(0, 0, 1, 1).is_ok()
}
