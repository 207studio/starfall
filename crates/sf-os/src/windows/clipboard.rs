use super::pure;
use ::windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use ::windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardOwner, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetWindowLongPtrW, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
    SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_RENDERFORMAT, WNDCLASSW,
};
use ::windows::core::w;
use anyhow::{Context, Result, bail, ensure};
use std::cell::Cell;
use std::time::{Duration, Instant};

const CF_UNICODETEXT: u32 = 13;

struct Pending {
    text: Vec<u8>,
    rendered: Cell<bool>,
}

fn put(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let target = GlobalLock(memory).cast::<u8>();
        if !target.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            let _ = GlobalUnlock(memory);
            if SetClipboardData(format, Some(HANDLE(memory.0))).is_ok() {
                return Ok(());
            }
        }
        let _ = GlobalFree(Some(memory));
    }
    bail!("클립보드에 내용을 올리지 못했어요")
}

fn read(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(memory);
        let source = GlobalLock(memory).cast::<u8>();
        if source.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(source, size).to_vec();
        let _ = GlobalUnlock(memory);
        Some(bytes)
    }
}

fn format_name(format: u32) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClipboardFormatNameW(format, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length.min(name.len())])
}

fn snapshot() -> Vec<(u32, Vec<u8>)> {
    let mut saved = Vec::new();
    let mut format = 0;
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            return saved;
        }
        if pure::is_copyable_format(format)
            && !matches!(
                format_name(format).as_str(),
                "DataObject" | "Ole Private Data"
            )
            && let Some(bytes) = read(format)
        {
            saved.push((format, bytes));
        }
    }
}

unsafe extern "system" fn render_on_demand(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if message == WM_RENDERFORMAT && wparam.0 == CF_UNICODETEXT as usize {
            let pending = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Pending;
            if let Some(pending) = pending.as_ref()
                && put(CF_UNICODETEXT, &pending.text).is_ok()
            {
                pending.rendered.set(true);
            }
            return LRESULT(0);
        }
        DefWindowProcW(window, message, wparam, lparam)
    }
}

fn pump(duration: Duration) {
    let deadline = Instant::now() + duration;
    loop {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&message) };
        }
        if Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

struct Open;

impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct Owner {
    window: HWND,
    pending: Box<Pending>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

impl Owner {
    fn new(text: &str) -> Result<Self> {
        let pending = Box::new(Pending {
            text: pure::clipboard_text(text)
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
            rendered: Cell::new(false),
        });
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = w!("StarfallPaste");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(render_on_demand),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
            .context("cannot create the clipboard owner window")?;
            SetWindowLongPtrW(window, GWLP_USERDATA, &raw const *pending as isize);
            Ok(Self { window, pending })
        }
    }

    fn open(&self) -> Result<Open> {
        for _ in 0..40 {
            if unsafe { OpenClipboard(Some(self.window)) }.is_ok() {
                return Ok(Open);
            }
            pump(Duration::from_millis(25));
        }
        bail!("다른 프로그램이 클립보드를 사용 중이라 붙여넣지 못했어요")
    }

    fn publish(&self) -> Result<()> {
        unsafe {
            EmptyClipboard()?;
            let marker =
                RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
            put(marker, &0u32.to_le_bytes())?;
            let _ = SetClipboardData(CF_UNICODETEXT, None);
            IsClipboardFormatAvailable(CF_UNICODETEXT).context("클립보드에 내용을 올리지 못했어요")
        }
    }

    fn swap_in(&self) -> Result<Vec<(u32, Vec<u8>)>> {
        let _open = self.open()?;
        let saved = snapshot();
        if let Err(error) = self.publish() {
            put_back(&saved);
            return Err(error);
        }
        Ok(saved)
    }

    fn await_read(&self, read_early: bool) -> Result<()> {
        if read_early {
            pump(Duration::from_millis(600));
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.pending.rendered.get() && Instant::now() < deadline {
            pump(Duration::from_millis(10));
        }
        ensure!(
            self.pending.rendered.get(),
            "대상 앱이 붙여넣기를 받지 않았어요. 입력란이 선택되어 있는지 확인해 주세요."
        );
        pump(Duration::from_millis(200));
        Ok(())
    }

    fn restore(&self, saved: &[(u32, Vec<u8>)], written: u32, rendered: bool) {
        let Ok(_open) = self.open() else {
            return;
        };
        let owned = unsafe { GetClipboardOwner() }.is_ok_and(|owner| owner == self.window);
        let current = unsafe { GetClipboardSequenceNumber() };
        if pure::clipboard_untouched(owned, rendered, written, current) {
            put_back(saved);
        }
    }
}

fn put_back(saved: &[(u32, Vec<u8>)]) {
    unsafe {
        if EmptyClipboard().is_err() {
            return;
        }
    }
    for (format, bytes) in saved {
        let _ = put(*format, bytes);
    }
}

pub fn paste(text: &str, send_shortcut: impl FnOnce() -> Result<()>) -> Result<()> {
    let owner = Owner::new(text)?;
    let saved = owner.swap_in()?;
    let written = unsafe { GetClipboardSequenceNumber() };
    pump(Duration::from_millis(50));
    let read_early = owner.pending.rendered.replace(false);
    let outcome = send_shortcut().and_then(|()| owner.await_read(read_early));
    let rendered = read_early || owner.pending.rendered.get();
    owner.restore(&saved, written, rendered);
    outcome
}
