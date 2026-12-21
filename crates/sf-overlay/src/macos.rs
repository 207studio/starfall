use crate::{OverlayCommand, OverlayPhase};
use sf_protocol::{Point, Rect};
use std::ffi::{CString, c_char, c_int};
use std::io::{self, BufRead, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const F_GETFL: c_int = 3;
const F_SETFL: c_int = 4;
const O_NONBLOCK: c_int = 0x0000_0004;

#[repr(C)]
#[derive(Clone, Copy)]
struct SfOverlayRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl From<Rect> for SfOverlayRect {
    fn from(rect: Rect) -> Self {
        Self {
            x: f64::from(rect.x),
            y: f64::from(rect.y),
            w: f64::from(rect.w),
            h: f64::from(rect.h),
        }
    }
}

impl SfOverlayRect {
    const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
    };
}

unsafe extern "C" {
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    fn sf_overlay_run();
    fn sf_overlay_update(
        display: SfOverlayRect,
        has_window: u8,
        window: SfOverlayRect,
        has_target: u8,
        target: SfOverlayRect,
        phase: u8,
        label_utf8: *const c_char,
        elapsed_ms: u64,
        has_cursor: u8,
        cursor_x: f64,
        cursor_y: f64,
        click_ripple: u8,
        has_gaze: u8,
        gaze_x: f64,
        gaze_y: f64,
    );
    fn sf_overlay_hide();
    fn sf_overlay_quit();
}

struct ChildState {
    child: Child,
    stdin: Option<ChildStdin>,
}

pub(crate) struct PlatformOverlay {
    alive: AtomicBool,
    state: Mutex<ChildState>,
}

impl std::fmt::Debug for PlatformOverlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlatformOverlay")
            .field("alive", &self.alive.load(Ordering::Relaxed))
            .finish()
    }
}

impl PlatformOverlay {
    pub(crate) fn spawn() -> Option<Arc<Self>> {
        let bin = resolve_overlay_bin()?;
        if !bin.is_file() {
            return None;
        }
        let mut child = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        set_nonblocking(stdin.as_raw_fd());
        Some(Arc::new(Self {
            alive: AtomicBool::new(true),
            state: Mutex::new(ChildState {
                child,
                stdin: Some(stdin),
            }),
        }))
    }

    pub(crate) fn is_active(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub(crate) fn send(&self, cmd: &OverlayCommand) {
        if !self.is_active() {
            return;
        }
        let Ok(mut payload) = serde_json::to_vec(cmd) else {
            return;
        };
        payload.push(b'\n');

        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        let Some(pipe) = guard.stdin.as_mut() else {
            self.alive.store(false, Ordering::Release);
            return;
        };

        let result = write_single_line(pipe, &payload);
        match result {
            WriteOutcome::Sent => {
                let _ = pipe.flush();
                if matches!(cmd, OverlayCommand::Quit) {
                    guard.stdin = None;
                    self.alive.store(false, Ordering::Release);
                }
            }
            WriteOutcome::WouldBlock => {}
            WriteOutcome::Broken => {
                guard.stdin = None;
                self.alive.store(false, Ordering::Release);
            }
        }
    }
}

impl Drop for PlatformOverlay {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        if let Some(mut pipe) = guard.stdin.take() {
            let _ = write_single_line(&mut pipe, b"{\"type\":\"quit\"}\n");
            let _ = pipe.flush();
            drop(pipe);
        }
        for _ in 0..40 {
            match guard.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => thread::sleep(Duration::from_millis(5)),
                Err(_) => return,
            }
        }
        let _ = guard.child.kill();
        let _ = guard.child.wait();
    }
}

enum WriteOutcome {
    Sent,
    WouldBlock,
    Broken,
}

fn write_single_line(pipe: &mut ChildStdin, payload: &[u8]) -> WriteOutcome {
    let mut offset = 0;
    while offset < payload.len() {
        match pipe.write(&payload[offset..]) {
            Ok(0) => return WriteOutcome::Broken,
            Ok(n) => offset += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                if offset == 0 {
                    return WriteOutcome::WouldBlock;
                }
                return WriteOutcome::Broken;
            }
            Err(_) => return WriteOutcome::Broken,
        }
    }
    WriteOutcome::Sent
}

fn set_nonblocking(fd: c_int) {
    unsafe {
        let flags = fcntl(fd, F_GETFL);
        if flags >= 0 {
            let _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK);
        }
    }
}

fn resolve_overlay_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("STARFALL_OVERLAY_BIN")
        && !path.is_empty()
    {
        return Some(PathBuf::from(path));
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("starfall-overlay")))
}

pub(crate) fn run() -> i32 {
    let _reader = thread::Builder::new()
        .name("sf-overlay-stdin".to_string())
        .spawn(read_stdin_loop);
    unsafe {
        sf_overlay_run();
    }
    0
}

fn read_stdin_loop() {
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(raw) = line else {
            break;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<OverlayCommand>(trimmed) {
            Ok(OverlayCommand::Show {
                display,
                window,
                target,
                cursor,
                click_ripple,
                gaze,
                phase,
                label,
                elapsed_ms,
            }) => dispatch_show(ShowPayload {
                display,
                window,
                target,
                cursor,
                click_ripple,
                gaze,
                phase,
                label: &label,
                elapsed_ms,
            }),
            Ok(OverlayCommand::Hide) => unsafe {
                sf_overlay_hide();
            },
            Ok(OverlayCommand::Quit) => {
                unsafe {
                    sf_overlay_quit();
                }
                return;
            }
            Err(_) => {}
        }
    }
    unsafe {
        sf_overlay_quit();
    }
}

struct ShowPayload<'a> {
    display: Rect,
    window: Option<Rect>,
    target: Option<Rect>,
    cursor: Option<Point>,
    click_ripple: bool,
    gaze: Option<Point>,
    phase: OverlayPhase,
    label: &'a str,
    elapsed_ms: u64,
}

fn dispatch_show(payload: ShowPayload<'_>) {
    let clean = payload.label.replace('\0', " ");
    let c_label = CString::new(clean).unwrap_or_default();
    let (has_window, win_rect) = match payload.window {
        Some(rect) => (1, SfOverlayRect::from(rect)),
        None => (0, SfOverlayRect::ZERO),
    };
    let (has_target, tgt_rect) = match payload.target {
        Some(rect) => (1, SfOverlayRect::from(rect)),
        None => (0, SfOverlayRect::ZERO),
    };
    let (has_cursor, cursor_x, cursor_y) = match payload.cursor {
        Some(point) => (1, f64::from(point.x), f64::from(point.y)),
        None => (0, 0.0, 0.0),
    };
    let (has_gaze, gaze_x, gaze_y) = match payload.gaze {
        Some(point) => (1, f64::from(point.x), f64::from(point.y)),
        None => (0, 0.0, 0.0),
    };
    let click_ripple = if has_cursor != 0 {
        u8::from(payload.click_ripple)
    } else {
        0
    };
    unsafe {
        sf_overlay_update(
            SfOverlayRect::from(payload.display),
            has_window,
            win_rect,
            has_target,
            tgt_rect,
            payload.phase.code(),
            c_label.as_ptr(),
            payload.elapsed_ms,
            has_cursor,
            cursor_x,
            cursor_y,
            click_ripple,
            has_gaze,
            gaze_x,
            gaze_y,
        );
    }
}
