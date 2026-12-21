use anyhow::{Context, Result, ensure};
use sf_protocol::{
    ActionCommand, DisplayInfo, InputMode, MouseButton, PermissionState, Point, Rect, UiNode,
    UiRole, UiTreeSnapshot, WindowSummary,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub mod mock;
pub use mock::MockOsBackend;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

#[derive(Clone, Debug, PartialEq)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub bytes_per_row: usize,
    pub bgra: Vec<u8>,
    pub display: DisplayInfo,
    pub timestamp_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct WindowInfo {
    pub pid: u32,
    pub owner_name: String,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
    pub is_target: bool,
    pub is_own: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct WindowProbe {
    pub frontmost_pid: u32,
    pub visible_count: usize,
    pub frontmost_bounds: Rect,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecOutcome {
    pub ok: bool,
    pub via: String,
    pub error: Option<String>,
    pub observed: BTreeMap<String, String>,
    pub cursor: Option<Point>,
    pub local_note: Option<String>,
}

#[async_trait::async_trait]
pub trait OsBackend: Send + Sync {
    fn os_name(&self) -> &'static str;
    fn check_permissions(&self, prompt: bool) -> PermissionState;
    fn displays(&self) -> Result<Vec<DisplayInfo>>;
    fn windows(&self, target_app: Option<&str>) -> Result<Vec<WindowInfo>>;
    fn capture_tree(&self, target_app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot>;
    fn capture_screen(
        &self,
        display_id: Option<u32>,
        exclude_bundle_ids: &[String],
    ) -> Result<RawFrame>;
    fn execute(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
        target_app: Option<&str>,
    ) -> Result<ExecOutcome>;
    fn release_all(&self) -> Result<()>;
    fn fast_window_probe(&self, target_app: Option<&str>) -> Option<WindowProbe> {
        let _ = target_app;
        None
    }
    fn inspect_point(
        &self,
        point: Point,
        target_app: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        let _ = (point, target_app);
        None
    }
}

pub fn window_summaries(windows: &[WindowInfo]) -> Vec<WindowSummary> {
    windows
        .iter()
        .filter(|w| w.layer == 0 && w.bounds.area() > 0 && !w.owner_name.is_empty())
        .map(|w| WindowSummary {
            app_name: w.owner_name.clone(),
            pid: w.pid,
            title: w.title.clone(),
            bounds: w.bounds,
            layer: w.layer,
            is_target: w.is_target,
        })
        .collect()
}

pub fn default_backend() -> Arc<dyn OsBackend> {
    #[cfg(target_os = "macos")]
    type Native = macos::MacOsBackend;
    #[cfg(target_os = "windows")]
    type Native = windows::WindowsBackend;
    #[cfg(target_os = "linux")]
    type Native = linux::LinuxBackend;
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    type Native = MockOsBackend;
    Arc::new(Native::default())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn limit(max_nodes: usize) -> usize {
    if max_nodes == 0 { 1500 } else { max_nodes }
}

fn snapshot(
    window: &WindowInfo,
    display: DisplayInfo,
    mut nodes: Vec<UiNode>,
    seq: u64,
    timestamp_ms: i64,
) -> Result<UiTreeSnapshot> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    for node in &mut nodes {
        if node.secure {
            node.value = None;
        }
    }
    let mut hasher = DefaultHasher::new();
    window.pid.hash(&mut hasher);
    window.title.hash(&mut hasher);
    display.id.hash(&mut hasher);
    display.width_px.hash(&mut hasher);
    display.height_px.hash(&mut hasher);
    display.width_pt.to_bits().hash(&mut hasher);
    display.height_pt.to_bits().hash(&mut hasher);
    display.scale_factor.to_bits().hash(&mut hasher);
    display.origin_x.hash(&mut hasher);
    display.origin_y.hash(&mut hasher);
    nodes.len().hash(&mut hasher);
    for node in &nodes {
        node.ref_id.hash(&mut hasher);
        node.role.hash(&mut hasher);
        node.name.hash(&mut hasher);
        node.value.hash(&mut hasher);
        node.bounds.hash(&mut hasher);
        node.enabled.hash(&mut hasher);
        node.focused.hash(&mut hasher);
        node.secure.hash(&mut hasher);
        node.actions.hash(&mut hasher);
        node.children_count.hash(&mut hasher);
    }
    Ok(UiTreeSnapshot {
        epoch: window.pid.into(),
        seq,
        timestamp_ms,
        app_name: window.owner_name.clone(),
        app_pid: window.pid,
        window_title: window.title.clone(),
        display,
        nodes,
        hash: format!("{:016x}", hasher.finish()),
    })
}

fn inspect_summary(node: &UiNode) -> BTreeMap<String, String> {
    let mut info = BTreeMap::new();
    if !node.ref_id.is_empty() {
        info.insert("ref".into(), node.ref_id.clone());
    }
    info.insert("role".into(), node.role.short_tag().into());
    info.insert("name".into(), node.name.clone());
    if !node.secure
        && let Some(value) = &node.value
        && !value.is_empty()
    {
        info.insert("value".into(), value.clone());
    }
    if node.secure {
        info.insert("secure".into(), "true".into());
    }
    info.insert("bounds".into(), serde_json::json!(node.bounds).to_string());
    info
}

fn sanitized_inspect_summary(mut node: UiNode) -> BTreeMap<String, String> {
    if node.secure {
        node.value = None;
    }
    node.ref_id.clear();
    inspect_summary(&node)
}

fn excluded(owner: &str, ids: &[String]) -> bool {
    let name = owner.to_ascii_lowercase();
    [
        "1password",
        "keychain access",
        "keychainaccess",
        "bitwarden",
    ]
    .iter()
    .any(|s| name.contains(s))
        || ids.iter().any(|id| owner.eq_ignore_ascii_case(id))
}

impl RawFrame {
    fn new(display: DisplayInfo, bgra: Vec<u8>, timestamp_ms: i64) -> Result<Self> {
        let (width, height) = (display.width_px, display.height_px);
        let bytes_per_row = (width as usize).checked_mul(4).context("invalid stride")?;
        ensure!(
            width > 0
                && height > 0
                && bytes_per_row.checked_mul(height as usize) == Some(bgra.len()),
            "invalid BGRA frame"
        );
        Ok(Self {
            width,
            height,
            bytes_per_row,
            bgra,
            display,
            timestamp_ms,
        })
    }

    fn fill(&mut self, rect: Rect, color: [u8; 4]) {
        let range = |start: i32, len: u32, origin: i32, points: f32, pixels: u32| {
            let scale = f64::from(pixels) / f64::from(points);
            let a = f64::from(start) - f64::from(origin);
            let lo = (a * scale).floor() as usize;
            let hi = ((a + f64::from(len)) * scale).ceil() as usize;
            lo.min(pixels as usize)..hi.min(pixels as usize)
        };
        let d = &self.display;
        let x = range(rect.x, rect.w, d.origin_x, d.width_pt, self.width);
        let y = range(rect.y, rect.h, d.origin_y, d.height_pt, self.height);
        if x.is_empty() || y.is_empty() {
            return;
        }
        for row in y {
            let offset = row * self.bytes_per_row;
            self.bgra[offset + x.start * 4..offset + x.end * 4]
                .as_chunks_mut::<4>()
                .0
                .fill(color);
        }
    }
}

fn target(windows: &[WindowInfo]) -> Result<&WindowInfo> {
    let first = windows
        .iter()
        .find(|w| w.is_target && w.layer == 0)
        .or_else(|| windows.iter().find(|w| w.is_target))
        .context("target application has no visible window")?;
    ensure!(
        first.pid > 0 && windows.iter().all(|w| !w.is_target || w.pid == first.pid),
        "ambiguous target application"
    );
    Ok(first)
}

fn contains(r: Rect, p: Point) -> bool {
    p.x >= r.x && p.y >= r.y && p.x.abs_diff(r.x) < r.w && p.y.abs_diff(r.y) < r.h
}

fn display_rect(d: &DisplayInfo) -> Rect {
    Rect::new(
        d.origin_x,
        d.origin_y,
        d.width_pt.max(0.0) as u32,
        d.height_pt.max(0.0) as u32,
    )
}

fn is_non_occluding_overlay(w: &WindowInfo) -> bool {
    if w.is_own || w.owner_name.eq_ignore_ascii_case("starfall-overlay") {
        return true;
    }
    w.layer >= 20
        && (w.owner_name.eq_ignore_ascii_case("Dock")
            || w.owner_name.eq_ignore_ascii_case("Window Server")
            || w.owner_name.eq_ignore_ascii_case("Wallpaper"))
}

fn topmost_occluder(windows: &[WindowInfo], point: Point) -> Option<&WindowInfo> {
    windows
        .iter()
        .find(|w| !is_non_occluding_overlay(w) && contains(w.bounds, point))
}

fn blocked(windows: &[WindowInfo], pid: u32, point: Point) -> Option<ExecOutcome> {
    match topmost_occluder(windows, point) {
        Some(w) if w.pid == pid => None,
        Some(w) => Some(ExecOutcome::refused(format!(
            "target occluded by {}",
            w.owner_name
        ))),
        None => Some(ExecOutcome::refused("point outside target window")),
    }
}

fn blocked_desktop_wide(
    displays: &[DisplayInfo],
    windows: &[WindowInfo],
    point: Point,
) -> Option<ExecOutcome> {
    if !displays.iter().any(|d| contains(display_rect(d), point)) {
        return Some(ExecOutcome::refused(format!(
            "point ({},{}) is outside active display bounds",
            point.x, point.y
        )));
    }
    if let Some(hit) = topmost_occluder(windows, point)
        && excluded(&hit.owner_name, &[])
    {
        return Some(ExecOutcome::refused(format!(
            "target occluded by protected app {}",
            hit.owner_name
        )));
    }
    None
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn inspect_point_excluded(
    windows: &[WindowInfo],
    point: Point,
    target_app: Option<&str>,
) -> bool {
    if target_app.is_some_and(|a| excluded(a, &[])) {
        return true;
    }
    if let Some(hit) = topmost_occluder(windows, point)
        && excluded(&hit.owner_name, &[])
    {
        return true;
    }
    windows
        .iter()
        .any(|w| w.is_target && excluded(&w.owner_name, &[]))
}

fn node_for<'a>(
    cmd: &ActionCommand,
    tree: Option<&'a UiTreeSnapshot>,
) -> Result<Option<(usize, &'a UiNode)>> {
    match cmd {
        ActionCommand::Click { count: 0, .. }
        | ActionCommand::ClickRef { count: 0, .. }
        | ActionCommand::ClickTarget { count: 0, .. } => {
            anyhow::bail!("click count must be positive")
        }
        ActionCommand::Press { keys } if keys.is_empty() => anyhow::bail!("empty key chord"),
        _ => {}
    }
    let Some(id) = cmd.target_ref() else {
        return Ok(None);
    };
    let mut candidates = tree
        .context("reference requires a UI snapshot")?
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.ref_id == id);
    let (index, node) = candidates.next().context("unknown UI reference")?;
    ensure!(candidates.next().is_none(), "ambiguous UI reference");
    ensure!(node.enabled, "disabled UI reference");
    ensure!(
        !matches!(cmd, ActionCommand::TypeRef { .. }) || node.role.is_text_input(),
        "reference is not a text input"
    );
    Ok(Some((index, node)))
}

fn center(bounds: Rect) -> Point {
    Point {
        x: bounds.x.saturating_add((bounds.w / 2) as i32),
        y: bounds.y.saturating_add((bounds.h / 2) as i32),
    }
}

fn points(cmd: &ActionCommand, node: Option<&UiNode>) -> Vec<Point> {
    use ActionCommand::*;
    if let Some(n) = node {
        return vec![center(n.bounds)];
    }
    match *cmd {
        Click { x, y, .. } | DoubleClick { x, y } | Move { x, y } | Scroll { x, y, .. } => {
            vec![Point { x, y }]
        }
        Drag { x1, y1, x2, y2 } => vec![Point { x: x1, y: y1 }, Point { x: x2, y: y2 }],
        Inspect { rect } => vec![center(rect)],
        _ => Vec::new(),
    }
}

impl ExecOutcome {
    fn success(via: &str, cursor: Option<Point>) -> Self {
        Self {
            ok: true,
            via: via.into(),
            cursor,
            ..Self::default()
        }
    }

    fn refused(error: impl Into<String>) -> Self {
        Self {
            via: "blocked".into(),
            error: Some(error.into()),
            ..Self::default()
        }
    }

    fn local(cmd: &ActionCommand, mode: InputMode, node: Option<&UiNode>) -> Option<Self> {
        use ActionCommand::*;
        let mut out = Self::success("local", points(cmd, node).last().copied());
        match cmd {
            Say { text } | Note { text } | Done { summary: text } | Fail { reason: text } => {
                out.local_note = Some(text.clone())
            }
            Wait { ms } if mode != InputMode::DryRun => {
                std::thread::sleep(std::time::Duration::from_millis((*ms).into()))
            }
            Wait { .. } | Inspect { .. } | Screenshot => {}
            _ if mode != InputMode::DryRun => return None,
            _ => {}
        }
        if mode == InputMode::DryRun {
            out.via = "dry_run".into();
        }
        if let Some(n) = node {
            out.observed.insert("ref".into(), n.ref_id.clone());
            out.observed
                .insert("bounds".into(), serde_json::json!(n.bounds).to_string());
        }
        Some(out)
    }
}

fn same_node(a: &UiNode, b: &UiNode) -> bool {
    a.ref_id == b.ref_id
        && a.role == b.role
        && a.name == b.name
        && a.bounds == b.bounds
        && a.secure == b.secure
        && a.enabled
}

#[cfg(target_os = "macos")]
fn near_bounds(a: Rect, b: Rect, tol: i32) -> bool {
    (a.x - b.x).abs() <= tol
        && (a.y - b.y).abs() <= tol
        && a.w.abs_diff(b.w) <= tol as u32
        && a.h.abs_diff(b.h) <= tol as u32
}

#[cfg(target_os = "macos")]
fn matches_node_relaxed(live: &UiNode, expected: &UiNode) -> bool {
    live.enabled
        && live.secure == expected.secure
        && live.role == expected.role
        && live.name == expected.name
        && near_bounds(live.bounds, expected.bounds, 12)
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum TypeSegment {
    Control(char),
    SingleAscii(char),
    UnicodeChunk(Vec<u16>),
}

#[cfg(any(target_os = "macos", test))]
fn chunk_type_segments(text: &str, max_utf16_units: usize) -> Vec<TypeSegment> {
    if text.is_empty() {
        return Vec::new();
    }
    if text.len() <= 8 && text.is_ascii() {
        return text
            .chars()
            .map(|ch| {
                if matches!(ch, '\n' | '\r' | '\t') {
                    TypeSegment::Control(ch)
                } else {
                    TypeSegment::SingleAscii(ch)
                }
            })
            .collect();
    }
    let cap = max_utf16_units.max(1);
    let mut segments = Vec::new();
    let mut chunk = Vec::new();
    let mut buf = [0u16; 2];
    for ch in text.chars() {
        if matches!(ch, '\n' | '\r' | '\t') {
            if !chunk.is_empty() {
                segments.push(TypeSegment::UnicodeChunk(std::mem::take(&mut chunk)));
            }
            segments.push(TypeSegment::Control(ch));
            continue;
        }
        let units = ch.encode_utf16(&mut buf);
        if !chunk.is_empty() && chunk.len() + units.len() > cap {
            segments.push(TypeSegment::UnicodeChunk(std::mem::take(&mut chunk)));
        }
        chunk.extend_from_slice(units);
    }
    if !chunk.is_empty() {
        segments.push(TypeSegment::UnicodeChunk(chunk));
    }
    segments
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyEventPlan {
    down_flags: u64,
    up_flags: u64,
    unicode_on_down: bool,
    unicode_on_up: bool,
}

#[cfg(any(target_os = "macos", test))]
fn is_non_ascii_text(text: &str) -> bool {
    !text.is_ascii()
}

#[cfg(any(target_os = "macos", test))]
fn unicode_key_flags(ch: char, held_flags: u64, char_flags: u64) -> KeyEventPlan {
    if !ch.is_ascii() {
        KeyEventPlan {
            down_flags: 0,
            up_flags: 0,
            unicode_on_down: true,
            unicode_on_up: false,
        }
    } else {
        let attach_unicode = !matches!(ch, '\n' | '\r' | '\t');
        KeyEventPlan {
            down_flags: held_flags | char_flags,
            up_flags: held_flags,
            unicode_on_down: attach_unicode,
            unicode_on_up: attach_unicode,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod desktop {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::linux::command;
    #[cfg(target_os = "windows")]
    use crate::windows::command;
    use serde_json::{Value, json};
    use std::{
        io::Write,
        process::Stdio,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn invoke(request: Value) -> Result<Vec<u8>> {
        let mut child = command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("desktop bridge unavailable")?;
        let sent = child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&request)?);
        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            "desktop bridge failed for {} ({})",
            request["op"],
            output.status
        );
        sent?;
        Ok(output.stdout)
    }

    fn read<T: serde::de::DeserializeOwned>(request: Value) -> Result<T> {
        Ok(serde_json::from_slice(&invoke(request)?)?)
    }

    fn launch_app(app: &str) -> Result<()> {
        ensure!(!app.trim().is_empty(), "application name is empty");
        #[cfg(target_os = "linux")]
        {
            if std::process::Command::new("gtk-launch")
                .arg(app)
                .status()
                .is_ok_and(|s| s.success())
            {
                return Ok(());
            }
            std::process::Command::new(app).spawn()?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            let status = std::process::Command::new("cmd")
                .args(["/C", "start", "", app])
                .status()?;
            ensure!(status.success(), "cmd start exited with {status}");
            Ok(())
        }
    }

    #[derive(Default)]
    pub struct Desktop {
        seq: AtomicU64,
        held: Mutex<Vec<ActionCommand>>,
    }

    impl Desktop {
        pub fn new() -> Self {
            Self::default()
        }

        fn release(held: &mut Vec<ActionCommand>, index: usize) -> Result<()> {
            let request = match &held[index] {
                ActionCommand::HoldMouse { button } => {
                    json!({"op":"input","action":{"op":"release_mouse","button":button}})
                }
                release => json!({"op":"input","action":release}),
            };
            let _: String = read(request)?;
            held.remove(index);
            Ok(())
        }
    }

    impl OsBackend for Desktop {
        fn os_name(&self) -> &'static str {
            std::env::consts::OS
        }
        fn check_permissions(&self, _: bool) -> PermissionState {
            read(json!({"op":"permissions"})).unwrap_or_else(|e| PermissionState {
                accessibility: false,
                screen_recording: false,
                input_monitoring: false,
                tier0_ax_ready: false,
                note: e.to_string(),
            })
        }
        fn displays(&self) -> Result<Vec<DisplayInfo>> {
            read(json!({"op":"displays"}))
        }
        fn windows(&self, app: Option<&str>) -> Result<Vec<WindowInfo>> {
            let mut windows: Vec<WindowInfo> = read(json!({"op":"windows"}))?;
            for w in &mut windows {
                w.is_own = w.pid == std::process::id();
                if let Some(name) = app {
                    w.is_target = !name.is_empty()
                        && (name.eq_ignore_ascii_case(&w.owner_name)
                            || name.parse::<u32>() == Ok(w.pid));
                }
            }
            Ok(windows)
        }
        fn capture_tree(&self, app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
            let windows = self.windows(app)?;
            let w = target(&windows)?;
            let budget = limit(max_nodes);
            let mut nodes: Vec<UiNode> =
                read(json!({"op":"tree","pid":w.pid,"limit":budget,"title":w.title}))?;
            nodes.truncate(budget);
            for n in &mut nodes {
                if n.secure {
                    n.value = None;
                }
            }
            let displays = self.displays()?;
            let d = displays
                .iter()
                .find(|d| contains(display_rect(d), center(w.bounds)))
                .or_else(|| displays.first())
                .context("no display")?;
            snapshot(
                w,
                d.clone(),
                nodes,
                self.seq.fetch_add(1, Ordering::Relaxed) + 1,
                now(),
            )
        }
        fn capture_screen(&self, id: Option<u32>, ids: &[String]) -> Result<RawFrame> {
            let d = self
                .displays()?
                .into_iter()
                .find(|d| id.is_none_or(|id| id == d.id))
                .context("unknown display")?;
            let windows = self.windows(None)?;
            let data = invoke(json!({"op":"screen","display":d}))?;
            let mut frame = RawFrame::new(d, data, now())?;
            for w in windows.into_iter().chain(self.windows(None)?) {
                if excluded(&w.owner_name, ids) {
                    frame.fill(w.bounds, [0, 0, 0, 255]);
                }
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
            use ActionCommand::*;
            let resolved = node_for(cmd, tree)?;
            let node = resolved.map(|(_, n)| n);
            if let Some(out) = ExecOutcome::local(cmd, mode, node) {
                return Ok(out);
            }
            match cmd {
                OpenApp { app } => {
                    return match launch_app(app) {
                        Ok(()) => {
                            let mut out = ExecOutcome::success("open_app", None);
                            out.observed.insert("app".into(), app.clone());
                            Ok(out)
                        }
                        Err(err) => Ok(ExecOutcome::refused(format!(
                            "failed to open {app}: {err}"
                        ))),
                    };
                }
                FocusApp { app } => {
                    if app.trim().is_empty() {
                        return Ok(ExecOutcome::refused("application name is empty"));
                    }
                    if read::<bool>(json!({"op":"focus_app","app":app})).unwrap_or(false) {
                        let mut out = ExecOutcome::success("focus_app", None);
                        out.observed.insert("app".into(), app.clone());
                        return Ok(out);
                    }
                    return match launch_app(app) {
                        Ok(()) => {
                            let mut out = ExecOutcome::success("focus_app", None);
                            out.observed.insert("app".into(), app.clone());
                            Ok(out)
                        }
                        Err(err) => Ok(ExecOutcome::refused(format!(
                            "failed to focus {app}: {err}"
                        ))),
                    };
                }
                OpenUrl { url } => {
                    #[cfg(target_os = "linux")]
                    let status = std::process::Command::new("xdg-open").arg(url).status();
                    #[cfg(target_os = "windows")]
                    let status = std::process::Command::new("cmd")
                        .args(["/C", "start", "", url])
                        .status();
                    return match status {
                        Ok(s) if s.success() => {
                            let mut out = ExecOutcome::success("open_url", None);
                            out.observed.insert("url".into(), url.clone());
                            Ok(out)
                        }
                        Ok(s) => Ok(ExecOutcome::refused(format!("failed to open URL ({s})"))),
                        Err(err) => Ok(ExecOutcome::refused(format!("failed to open URL: {err}"))),
                    };
                }
                _ => {}
            }
            let mut held = self.held.lock().unwrap();
            if matches!(cmd, Release { .. } | ReleaseMouse) {
                if let Some(i) = held
                    .iter()
                    .position(|x| x == cmd || matches!((x, cmd), (HoldMouse { .. }, ReleaseMouse)))
                {
                    Self::release(&mut held, i)?;
                }
                return Ok(ExecOutcome::success("release", None));
            }
            let desktop_wide = mode == InputMode::Drive && app.is_none();
            let target_win = if desktop_wide && resolved.is_none() {
                None
            } else {
                let windows = self.windows(app)?;
                let w = target(&windows)?.clone();
                if !desktop_wide {
                    ensure!(
                        tree.is_none_or(|t| t.app_pid == w.pid),
                        "target PID changed"
                    );
                }
                Some(w)
            };
            let mut path = points(cmd, node);
            let mut request = json!({
                "op": "input",
                "pid": target_win.as_ref().map_or(0, |w| w.pid),
                "title": target_win.as_ref().map_or("", |w| w.title.as_str()),
                "action": cmd,
                "mode": mode,
            });
            if let Some((index, n)) = resolved {
                let w = target_win
                    .as_ref()
                    .context("reference requires a visible target window")?;
                let mut expected = n.clone();
                expected.value = None;
                request["node"] = json!(expected);
                request["limit"] = json!(index + 1);
                if mode == InputMode::Drive {
                    let live = self.capture_tree(app, index + 1)?;
                    ensure!(
                        live.app_pid == w.pid && live.nodes.last().is_some_and(|v| same_node(v, n)),
                        "stale reference"
                    );
                    ensure!(n.bounds.area() > 0, "reference has no clickable bounds");
                }
            }
            if mode == InputMode::Drive {
                if matches!(cmd, HoldMouse { .. }) {
                    path.push(read(json!({"op":"cursor"}))?);
                }
                if desktop_wide {
                    if !path.is_empty() {
                        let displays = self.displays()?;
                        let stack = self.windows(None)?;
                        for &p in &path {
                            if let Some(out) = blocked_desktop_wide(&displays, &stack, p) {
                                return Ok(out);
                            }
                        }
                    }
                } else {
                    let w = target_win
                        .as_ref()
                        .context("target application has no visible window")?;
                    let stack = self.windows(None)?;
                    for &p in &path {
                        if let Some(out) = blocked(&stack, w.pid, p) {
                            return Ok(out);
                        }
                    }
                    if (path.is_empty() || matches!(cmd, TypeRef { .. }))
                        && !stack.iter().any(|x| x.pid == w.pid && x.is_target)
                    {
                        return Ok(ExecOutcome::refused("keyboard target is not frontmost"));
                    }
                }
            } else if node.is_none() {
                return Ok(ExecOutcome::refused(
                    "background input requires an accessible reference",
                ));
            }
            let release = match cmd {
                Hold { key } => Some(Release { key: key.clone() }),
                HoldMouse { .. } => Some(cmd.clone()),
                _ => None,
            };
            if let Some(release) = &release {
                ensure!(
                    !held.iter().any(|x| x == release
                        || matches!((x, release), (HoldMouse { .. }, HoldMouse { .. }))),
                    "input already held"
                );
            }
            let point = path.last().copied();
            request["point"] = json!(point);
            let via: String = read(request)?;
            if let Some(release) = release {
                held.push(release);
            }
            Ok(ExecOutcome::success(&via, point))
        }
        fn release_all(&self) -> Result<()> {
            let mut held = self.held.lock().unwrap();
            let mut result = Ok(());
            for i in (0..held.len()).rev() {
                result = result.and(Self::release(&mut held, i));
            }
            result
        }
        fn fast_window_probe(&self, _target_app: Option<&str>) -> Option<WindowProbe> {
            read::<Option<WindowProbe>>(json!({"op":"probe"}))
                .ok()
                .flatten()
        }
        fn inspect_point(
            &self,
            point: Point,
            target_app: Option<&str>,
        ) -> Option<BTreeMap<String, String>> {
            if target_app.is_some_and(|a| excluded(a, &[])) {
                return None;
            }
            let stack = self.windows(target_app).ok()?;
            if inspect_point_excluded(&stack, point, target_app) {
                return None;
            }
            let node = read::<Option<UiNode>>(json!({
                "op": "inspect_point",
                "point": point,
                "app": target_app,
            }))
            .ok()
            .flatten()?;
            Some(sanitized_inspect_summary(node))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_window() -> WindowInfo {
        WindowInfo {
            pid: 42,
            owner_name: "Directory".into(),
            title: "Contacts".into(),
            bounds: Rect::new(0, 0, 800, 600),
            layer: 0,
            is_target: true,
            is_own: false,
        }
    }

    fn sample_node(ref_id: &str, secure: bool, value: Option<&str>) -> UiNode {
        UiNode {
            ref_id: ref_id.into(),
            role: UiRole::TextField,
            name: "Field".into(),
            value: value.map(str::to_owned),
            bounds: Rect::new(10, 20, 100, 30),
            enabled: true,
            focused: false,
            secure,
            actions: vec!["AXValue".into()],
            children_count: 0,
        }
    }

    #[test]
    fn snapshot_hash_is_stable_sensitive_and_strips_secure_values() -> Result<()> {
        let win = sample_window();
        let display = DisplayInfo::default();
        let base_nodes = vec![
            sample_node("@e1", false, Some("hello")),
            sample_node("@e2", true, Some("secret-one")),
        ];
        let a = snapshot(&win, display.clone(), base_nodes.clone(), 1, 100)?;
        let b = snapshot(&win, display.clone(), base_nodes, 99, 9999)?;
        assert_eq!(a.hash.len(), 16);
        assert!(a.hash.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(a.hash, b.hash);
        assert_eq!(a.nodes[1].value, None);

        let diff_secret = snapshot(
            &win,
            display.clone(),
            vec![
                sample_node("@e1", false, Some("hello")),
                sample_node("@e2", true, Some("secret-two")),
            ],
            2,
            200,
        )?;
        assert_eq!(a.hash, diff_secret.hash);
        assert_eq!(diff_secret.nodes[1].value, None);

        let diff_value = snapshot(
            &win,
            display.clone(),
            vec![
                sample_node("@e1", false, Some("world")),
                sample_node("@e2", true, None),
            ],
            3,
            300,
        )?;
        assert_ne!(a.hash, diff_value.hash);

        let mut diff_win = win.clone();
        diff_win.title = "Updated".into();
        assert_ne!(
            a.hash,
            snapshot(&diff_win, display.clone(), a.nodes.clone(), 4, 400)?.hash
        );

        let mut diff_display = display.clone();
        diff_display.scale_factor = 2.0;
        assert_ne!(
            a.hash,
            snapshot(&win, diff_display, a.nodes.clone(), 5, 500)?.hash
        );

        let mut diff_bounds = a.nodes.clone();
        diff_bounds[0].bounds.x += 1;
        assert_ne!(a.hash, snapshot(&win, display, diff_bounds, 6, 600)?.hash);

        let secure_summary = inspect_summary(&sample_node("@e2", true, Some("leaked-secret")));
        assert_eq!(secure_summary.get("value"), None);
        assert_eq!(secure_summary.get("secure").map(String::as_str), Some("true"));
        assert!(!format!("{secure_summary:?}").contains("leaked-secret"));
        Ok(())
    }

    #[test]
    fn node_for_rejects_zero_count_click_target() {
        let err = node_for(
            &ActionCommand::ClickTarget {
                target: "Search".into(),
                button: MouseButton::Left,
                count: 0,
            },
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("positive"));
        assert!(
            node_for(
                &ActionCommand::ClickTarget {
                    target: "Search".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                None,
            )
            .is_ok()
        );
    }

    #[test]
    fn window_probe_deserializes_from_bridge_json() -> Result<()> {
        let probe: WindowProbe = serde_json::from_str(
            r#"{"frontmost_pid":1234,"visible_count":5,"frontmost_bounds":{"x":10,"y":20,"w":1280,"h":720}}"#,
        )?;
        assert_eq!(
            probe,
            WindowProbe {
                frontmost_pid: 1234,
                visible_count: 5,
                frontmost_bounds: Rect::new(10, 20, 1280, 720),
            }
        );
        let empty: Option<WindowProbe> = serde_json::from_str("null")?;
        assert_eq!(empty, None);
        let present: Option<WindowProbe> = serde_json::from_str(
            r#"{"frontmost_pid":7,"visible_count":1,"frontmost_bounds":{"x":0,"y":0,"w":640,"h":480}}"#,
        )?;
        assert_eq!(present.map(|p| p.frontmost_pid), Some(7));
        Ok(())
    }

    #[test]
    fn sanitized_inspect_summary_strips_ref_and_secure_value() {
        let secure = sanitized_inspect_summary(sample_node("@e7", true, Some("top-secret")));
        assert_eq!(secure.get("ref"), None);
        assert_eq!(secure.get("value"), None);
        assert_eq!(secure.get("secure").map(String::as_str), Some("true"));
        assert!(!format!("{secure:?}").contains("top-secret"));

        let plain = sanitized_inspect_summary(sample_node("@e3", false, Some("visible")));
        assert_eq!(plain.get("ref"), None);
        assert_eq!(plain.get("value").map(String::as_str), Some("visible"));
        assert_eq!(plain.get("secure"), None);
        assert_eq!(plain.get("role").map(String::as_str), Some("input"));
    }

    #[test]
    fn desktop_wide_checks_display_bounds_and_excluded_windows() {
        let displays = vec![
            DisplayInfo {
                id: 0,
                width_px: 1440,
                height_px: 900,
                width_pt: 1440.0,
                height_pt: 900.0,
                scale_factor: 1.0,
                origin_x: 0,
                origin_y: 0,
            },
            DisplayInfo {
                id: 1,
                width_px: 1280,
                height_px: 800,
                width_pt: 1280.0,
                height_pt: 800.0,
                scale_factor: 1.0,
                origin_x: -1280,
                origin_y: 0,
            },
        ];
        let windows = vec![
            WindowInfo {
                pid: 99,
                owner_name: "1Password".into(),
                title: "Vault".into(),
                bounds: Rect::new(100, 100, 300, 200),
                layer: 0,
                is_target: false,
                is_own: false,
            },
            WindowInfo {
                pid: 42,
                owner_name: "Notes".into(),
                title: "Draft".into(),
                bounds: Rect::new(50, 50, 800, 600),
                layer: 0,
                is_target: true,
                is_own: false,
            },
            WindowInfo {
                pid: 88,
                owner_name: "Bitwarden".into(),
                title: "Locked".into(),
                bounds: Rect::new(500, 200, 200, 200),
                layer: 0,
                is_target: false,
                is_own: false,
            },
        ];

        assert_eq!(
            blocked_desktop_wide(&displays, &windows, Point { x: 600, y: 300 }),
            None
        );
        assert_eq!(
            blocked_desktop_wide(&displays, &windows, Point { x: -500, y: 400 }),
            None
        );

        let occluded = blocked_desktop_wide(&displays, &windows, Point { x: 200, y: 200 })
            .expect("expected protected app occlusion");
        assert!(!occluded.ok);
        assert!(
            occluded
                .error
                .as_deref()
                .is_some_and(|e| e.contains("protected app") && e.contains("1Password"))
        );

        let offscreen = blocked_desktop_wide(&displays, &windows, Point { x: 2000, y: 200 })
            .expect("expected out-of-bounds refusal");
        assert!(!offscreen.ok);
        assert!(
            offscreen
                .error
                .as_deref()
                .is_some_and(|e| e.contains("outside active display bounds"))
        );

        assert!(inspect_point_excluded(
            &windows,
            Point { x: 200, y: 200 },
            None
        ));
        assert!(!inspect_point_excluded(
            &windows,
            Point { x: 600, y: 300 },
            None
        ));
        assert!(inspect_point_excluded(
            &windows,
            Point { x: 600, y: 300 },
            Some("Bitwarden")
        ));
        let mut target_excluded = windows.clone();
        target_excluded[1].owner_name = "Keychain Access".into();
        assert!(inspect_point_excluded(
            &target_excluded,
            Point { x: -500, y: 400 },
            None
        ));
    }

    #[test]
    fn system_chrome_backdrops_do_not_occlude_or_mask_protected_apps() {
        let displays = vec![DisplayInfo {
            id: 0,
            width_px: 1920,
            height_px: 1080,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale_factor: 1.0,
            origin_x: 0,
            origin_y: 0,
        }];
        let windows = vec![
            WindowInfo {
                pid: 1,
                owner_name: "Window Server".into(),
                title: "Menubar".into(),
                bounds: Rect::new(0, 0, 1920, 30),
                layer: 24,
                is_target: false,
                is_own: false,
            },
            WindowInfo {
                pid: 2,
                owner_name: "Dock".into(),
                title: "Dock".into(),
                bounds: Rect::new(0, 0, 1920, 1080),
                layer: 20,
                is_target: false,
                is_own: false,
            },
            WindowInfo {
                pid: 3,
                owner_name: "starfall-overlay".into(),
                title: String::new(),
                bounds: Rect::new(0, 0, 1920, 1080),
                layer: 101,
                is_target: false,
                is_own: false,
            },
            WindowInfo {
                pid: 99,
                owner_name: "1Password".into(),
                title: "Vault".into(),
                bounds: Rect::new(100, 100, 300, 200),
                layer: 0,
                is_target: false,
                is_own: false,
            },
            WindowInfo {
                pid: 42,
                owner_name: "ego lite".into(),
                title: "X".into(),
                bounds: Rect::new(400, 30, 1400, 950),
                layer: 0,
                is_target: true,
                is_own: false,
            },
        ];

        assert_eq!(blocked(&windows, 42, Point { x: 1050, y: 700 }), None);

        let protected = blocked_desktop_wide(&displays, &windows, Point { x: 200, y: 200 })
            .expect("Dock backdrop must not shadow protected app underneath");
        assert!(
            protected
                .error
                .as_deref()
                .is_some_and(|e| e.contains("protected app") && e.contains("1Password"))
        );
        assert!(inspect_point_excluded(
            &windows,
            Point { x: 200, y: 200 },
            None
        ));

        let real_modal = vec![
            WindowInfo {
                pid: 77,
                owner_name: "Overlay".into(),
                title: "Modal".into(),
                bounds: Rect::new(500, 200, 400, 300),
                layer: 1,
                is_target: false,
                is_own: false,
            },
            windows[4].clone(),
        ];
        assert!(
            blocked(&real_modal, 42, Point { x: 600, y: 300 })
                .and_then(|o| o.error)
                .is_some_and(|e| e.contains("occluded by Overlay"))
        );
    }

    #[test]
    fn macos_non_ascii_helpers_handle_hangul_emoji_and_ascii() {
        assert!(!is_non_ascii_text(""));
        assert!(!is_non_ascii_text("hello 123!"));
        assert!(is_non_ascii_text("안녕하세요"));
        assert!(is_non_ascii_text("hello 한글"));
        assert!(is_non_ascii_text("ship 🚀"));

        assert_eq!(
            unicode_key_flags('한', 0x20000, 0x20000),
            KeyEventPlan {
                down_flags: 0,
                up_flags: 0,
                unicode_on_down: true,
                unicode_on_up: false,
            }
        );
        assert_eq!(
            unicode_key_flags('🚀', 0x100000, 0),
            KeyEventPlan {
                down_flags: 0,
                up_flags: 0,
                unicode_on_down: true,
                unicode_on_up: false,
            }
        );
        assert_eq!(
            unicode_key_flags('A', 0x100000, 0x20000),
            KeyEventPlan {
                down_flags: 0x120000,
                up_flags: 0x100000,
                unicode_on_down: true,
                unicode_on_up: true,
            }
        );
        assert_eq!(
            unicode_key_flags('\n', 0x100000, 0),
            KeyEventPlan {
                down_flags: 0x100000,
                up_flags: 0x100000,
                unicode_on_down: false,
                unicode_on_up: false,
            }
        );
        assert_eq!(
            unicode_key_flags('\t', 0, 0),
            KeyEventPlan {
                down_flags: 0,
                up_flags: 0,
                unicode_on_down: false,
                unicode_on_up: false,
            }
        );
    }

    fn decode_type_segments(segments: &[TypeSegment]) -> String {
        let mut out = String::new();
        for seg in segments {
            match seg {
                TypeSegment::Control(ch) | TypeSegment::SingleAscii(ch) => out.push(*ch),
                TypeSegment::UnicodeChunk(units) => {
                    let text = String::from_utf16(units)
                        .expect("chunk must contain valid UTF-16 without split surrogates");
                    out.push_str(&text);
                }
            }
        }
        out
    }

    #[test]
    fn chunk_type_segments_short_ascii_uses_single_ascii_and_controls() {
        assert_eq!(chunk_type_segments("", 16), Vec::new());

        let calc = chunk_type_segments("1234*56=", 16);
        assert_eq!(
            calc,
            vec![
                TypeSegment::SingleAscii('1'),
                TypeSegment::SingleAscii('2'),
                TypeSegment::SingleAscii('3'),
                TypeSegment::SingleAscii('4'),
                TypeSegment::SingleAscii('*'),
                TypeSegment::SingleAscii('5'),
                TypeSegment::SingleAscii('6'),
                TypeSegment::SingleAscii('='),
            ]
        );
        assert_eq!(decode_type_segments(&calc), "1234*56=");

        let with_ctrl = chunk_type_segments("a\tb\nc\r", 16);
        assert_eq!(
            with_ctrl,
            vec![
                TypeSegment::SingleAscii('a'),
                TypeSegment::Control('\t'),
                TypeSegment::SingleAscii('b'),
                TypeSegment::Control('\n'),
                TypeSegment::SingleAscii('c'),
                TypeSegment::Control('\r'),
            ]
        );
        assert_eq!(decode_type_segments(&with_ctrl), "a\tb\nc\r");

        let nine = chunk_type_segments("123456789", 16);
        assert!(matches!(nine.as_slice(), [TypeSegment::UnicodeChunk(u)] if u.len() == 9));
        assert_eq!(decode_type_segments(&nine), "123456789");
    }

    #[test]
    fn chunk_type_segments_preserves_surrogate_pairs_and_korean_symbols() {
        let boundary = "aaaaaaaaaaaaaaa🚀b";
        let segs = chunk_type_segments(boundary, 16);
        assert_eq!(segs.len(), 2);
        match &segs[0] {
            TypeSegment::UnicodeChunk(u) => assert_eq!(u.len(), 15),
            other => panic!("expected UnicodeChunk, got {other:?}"),
        }
        match &segs[1] {
            TypeSegment::UnicodeChunk(u) => {
                assert_eq!(u.len(), 3);
                assert_eq!(&u[..2], &[0xD83D, 0xDE80]);
            }
            other => panic!("expected UnicodeChunk, got {other:?}"),
        }
        assert_eq!(decode_type_segments(&segs), boundary);

        let emojis = "🚀🚀🚀🚀🚀🚀🚀🚀🚀";
        let emoji_segs = chunk_type_segments(emojis, 16);
        assert_eq!(emoji_segs.len(), 2);
        assert!(matches!(&emoji_segs[0], TypeSegment::UnicodeChunk(u) if u.len() == 16));
        assert!(matches!(&emoji_segs[1], TypeSegment::UnicodeChunk(u) if u.len() == 2));
        assert_eq!(decode_type_segments(&emoji_segs), emojis);

        let tight = "a🚀b🚀c";
        let tight_segs = chunk_type_segments(tight, 3);
        for seg in &tight_segs {
            match seg {
                TypeSegment::UnicodeChunk(u) => assert!(!u.is_empty() && u.len() <= 3),
                other => panic!("expected UnicodeChunk, got {other:?}"),
            }
        }
        assert_eq!(decode_type_segments(&tight_segs), tight);

        let rich = "안녕하세요 Starfall Neon Warp 🚀\n• 항목 1: 3×4 → 12µs\t완료!\r\n두 번째 줄도 한글과 emoji 🎉🔥 및 기호 •×→µ 를 포함해서 충분히 길게 테스트합니다 0123456789abcdef 🚀";
        let rich_segs = chunk_type_segments(rich, 16);
        let controls: Vec<char> = rich_segs
            .iter()
            .filter_map(|s| match s {
                TypeSegment::Control(ch) => Some(*ch),
                _ => None,
            })
            .collect();
        assert_eq!(controls, vec!['\n', '\t', '\r', '\n']);
        for seg in &rich_segs {
            if let TypeSegment::UnicodeChunk(u) = seg {
                assert!(!u.is_empty() && u.len() <= 16);
                let decoded = String::from_utf16(u).expect("valid UTF-16");
                assert!(!decoded.contains(['\n', '\r', '\t']));
            }
            assert!(!matches!(seg, TypeSegment::SingleAscii(_)));
        }
        assert_eq!(decode_type_segments(&rich_segs), rich);

        let edge_controls = "\n\r\t한글\t\r\nlong ascii tail\n";
        let edge_segs = chunk_type_segments(edge_controls, 16);
        let edge_ctrls: Vec<char> = edge_segs
            .iter()
            .filter_map(|s| match s {
                TypeSegment::Control(ch) => Some(*ch),
                _ => None,
            })
            .collect();
        assert_eq!(edge_ctrls, vec!['\n', '\r', '\t', '\t', '\r', '\n', '\n']);
        assert_eq!(decode_type_segments(&edge_segs), edge_controls);
    }
}
