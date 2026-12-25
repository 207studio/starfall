use anyhow::{Context, Result, ensure};
use sf_protocol::{
    ActionCommand, DispatchOutcome, DisplayInfo, InputMode, MouseButton, PermissionState, Point,
    Rect, Rung, UiNode, UiRole, UiTreeSnapshot, WindowSummary,
};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub mod behind;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod desktop;
pub mod mock;
pub mod rpc;
pub mod scenario;
pub use behind::{
    AX_ENHANCED_ATTR, AX_MANUAL_ATTR, AxEnhanceGuard, AxEnhanceStatus, AxFlagTarget,
    NEEDS_FRONT_CODE,
};
pub use mock::MockOsBackend;
pub use scenario::{ScenarioBackend, ScenarioConfig};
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

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WindowInfo {
    pub pid: u32,
    pub owner_name: String,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
    pub is_target: bool,
    pub is_own: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WindowProbe {
    pub frontmost_pid: u32,
    pub visible_count: usize,
    pub frontmost_bounds: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExecOutcome {
    pub ok: bool,
    pub outcome: DispatchOutcome,
    pub via: String,
    pub error: Option<String>,
    pub observed: BTreeMap<String, String>,
    pub cursor: Option<Point>,
    pub local_note: Option<String>,
}

impl Default for ExecOutcome {
    fn default() -> Self {
        Self {
            ok: false,
            outcome: DispatchOutcome::NotDispatched {
                reason: String::new(),
            },
            via: String::new(),
            error: None,
            observed: BTreeMap::new(),
            cursor: None,
            local_note: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CapabilityProbe {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub ready: bool,
    pub required: bool,
    pub install_hint: Option<String>,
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
    fn window_positions_are_known(&self) -> bool;
    fn keyboard_focus(&self) -> Result<WindowInfo>;
    fn cursor_point(&self) -> Result<Point>;
    fn capability_probes(&self) -> Vec<CapabilityProbe> {
        Vec::new()
    }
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenableUrl(String);

impl OpenableUrl {
    pub fn parse(raw: &str) -> Option<Self> {
        let url = raw.trim();
        if url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '`'))
        {
            return None;
        }
        let (scheme, rest) = url.split_once(':')?;
        let opens = match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => rest.strip_prefix("//").is_some_and(names_a_host),
            "mailto" => !rest.is_empty(),
            _ => false,
        };
        opens.then(|| Self(url.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn names_a_host(after_slashes: &str) -> bool {
    let authority = after_slashes
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    let address = authority.rsplit('@').next().unwrap_or_default();
    let host = match address.strip_prefix('[') {
        Some(v6) => v6.split(']').next(),
        None => address.split(':').next(),
    };
    host.is_some_and(|host| !host.is_empty())
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum TextEntry {
    MayPaste,
    KeystrokesOnly,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl TextEntry {
    fn for_node(node: Option<&UiNode>) -> Self {
        if node.is_some_and(|n| n.secure) {
            Self::KeystrokesOnly
        } else {
            Self::MayPaste
        }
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
        node.parent.hash(&mut hasher);
        node.depth.hash(&mut hasher);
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

fn display_rect(d: &DisplayInfo) -> Rect {
    Rect::new(
        d.origin_x,
        d.origin_y,
        d.width_pt.max(0.0) as u32,
        d.height_pt.max(0.0) as u32,
    )
}

pub fn is_non_occluding_overlay(w: &WindowInfo) -> bool {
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
        .find(|w| !is_non_occluding_overlay(w) && w.bounds.contains(point))
}

fn is_other_starfall_hud(w: &WindowInfo) -> bool {
    !w.is_own
        && ["starfall", "starfall-hud"]
            .iter()
            .any(|name| w.owner_name.eq_ignore_ascii_case(name))
}

fn occluded_by_hud(w: &WindowInfo) -> ExecOutcome {
    ExecOutcome::refused(format!(
        "target occluded by another Starfall HUD bar ({}, pid {}); move or close that bar",
        w.owner_name, w.pid
    ))
}

fn blocked(windows: &[WindowInfo], pid: u32, point: Point) -> Option<ExecOutcome> {
    match topmost_occluder(windows, point) {
        Some(w) if w.pid == pid => None,
        Some(w) if is_other_starfall_hud(w) => Some(occluded_by_hud(w)),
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
    if !displays.iter().any(|d| display_rect(d).contains(point)) {
        return Some(ExecOutcome::refused(format!(
            "point ({},{}) is outside active display bounds",
            point.x, point.y
        )));
    }
    let hit = topmost_occluder(windows, point)?;
    if excluded(&hit.owner_name, &[]) {
        return Some(ExecOutcome::refused(format!(
            "target occluded by protected app {}",
            hit.owner_name
        )));
    }
    is_other_starfall_hud(hit).then(|| occluded_by_hud(hit))
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn inspect_point_excluded(windows: &[WindowInfo], point: Point, target_app: Option<&str>) -> bool {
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
        !matches!(
            cmd,
            ActionCommand::TypeRef { .. } | ActionCommand::PasteRef { .. }
        ) || node.role.is_text_input(),
        "reference is not a text input"
    );
    Ok(Some((index, node)))
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn keystrokes_for_secure_fields<'a>(
    cmd: &'a ActionCommand,
    node: Option<&UiNode>,
) -> Cow<'a, ActionCommand> {
    match cmd {
        ActionCommand::PasteRef { target_ref, text } if node.is_some_and(|n| n.secure) => {
            Cow::Owned(ActionCommand::TypeRef {
                target_ref: target_ref.clone(),
                text: text.clone(),
            })
        }
        _ => Cow::Borrowed(cmd),
    }
}

fn points(cmd: &ActionCommand, node: Option<&UiNode>) -> Vec<Point> {
    use ActionCommand::*;
    if let Some(n) = node {
        return vec![n.bounds.center()];
    }
    match *cmd {
        Click { x, y, .. } | DoubleClick { x, y } | Move { x, y } | Scroll { x, y, .. } => {
            vec![Point { x, y }]
        }
        Drag { x1, y1, x2, y2 } => vec![Point { x: x1, y: y1 }, Point { x: x2, y: y2 }],
        Inspect { rect } => vec![rect.center()],
        _ => Vec::new(),
    }
}

impl ExecOutcome {
    pub fn infer_rung(via: &str) -> Option<Rung> {
        match via {
            "AXPress" => Some(Rung::AxAction),
            "AXFocus" | "AXValue" | "UIA" => Some(Rung::AxAttribute),
            "menu" | "AXMenu" => Some(Rung::Menu),
            "post_to_pid" | "CGEventPostToPid" | "PostMessage" => Some(Rung::PostToPid),
            "hid" | "CGEventPost" | "SendInput" => Some(Rung::Hid),
            _ => None,
        }
    }

    pub fn confirmed(via: impl Into<String>, rung: Option<Rung>, cursor: Option<Point>) -> Self {
        let via = via.into();
        let rung = rung.or_else(|| Self::infer_rung(&via));
        Self {
            ok: true,
            outcome: DispatchOutcome::Confirmed { rung },
            via,
            cursor,
            ..Self::default()
        }
    }

    pub fn unknown_after_dispatch(
        via: impl Into<String>,
        rung: Option<Rung>,
        reason: impl Into<String>,
    ) -> Self {
        let via = via.into();
        let rung = rung.or_else(|| Self::infer_rung(&via));
        let reason = reason.into();
        Self {
            ok: false,
            outcome: DispatchOutcome::UnknownAfterDispatch {
                rung,
                reason: reason.clone(),
            },
            via,
            error: Some(reason),
            ..Self::default()
        }
    }

    pub fn not_dispatched(via: impl Into<String>, reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            ok: false,
            outcome: DispatchOutcome::NotDispatched {
                reason: reason.clone(),
            },
            via: via.into(),
            error: Some(reason),
            ..Self::default()
        }
    }

    pub fn success(via: &str, cursor: Option<Point>) -> Self {
        Self::confirmed(via, Self::infer_rung(via), cursor)
    }

    pub fn refused(error: impl Into<String>) -> Self {
        Self::not_dispatched("blocked", error)
    }

    pub fn needs_front(what: &str) -> Self {
        Self::not_dispatched(
            NEEDS_FRONT_CODE,
            format!("{NEEDS_FRONT_CODE}: {what} needs the app in front"),
        )
    }

    fn local(cmd: &ActionCommand, mode: InputMode, node: Option<&UiNode>) -> Option<Self> {
        use ActionCommand::*;
        let mut out = Self::success("local", points(cmd, node).last().copied());
        match cmd {
            Say { text }
            | Note { text }
            | Done { summary: text }
            | Fail { reason: text }
            | AskUser { prompt: text } => out.local_note = Some(text.clone()),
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
            parent: None,
            depth: 0,
        }
    }

    #[test]
    fn only_web_and_mail_addresses_are_openable() {
        for (raw, opened) in [
            ("http://a.test", "http://a.test"),
            (
                " HTTPS://a.test/x?y=1&z=2|calc ",
                "HTTPS://a.test/x?y=1&z=2|calc",
            ),
            ("\thttps://user@[::1]:8080/\n", "https://user@[::1]:8080/"),
            ("mailto:a@b.test?subject=hi", "mailto:a@b.test?subject=hi"),
        ] {
            assert_eq!(
                OpenableUrl::parse(raw).as_ref().map(OpenableUrl::as_str),
                Some(opened),
                "{raw:?}"
            );
        }
        for raw in [
            "",
            "file:///etc/passwd",
            "-aTerminal",
            " -aTerminal",
            "--help",
            "javascript:alert(1)",
            "ssh://host",
            "ms-settings:",
            "x-apple.systempreferences:com.apple.preference",
            "calc.exe",
            "C:\\Windows\\notepad.exe",
            "https:",
            "https:calc",
            "https://",
            "https:///C:/x",
            "https://?q",
            "https://:80/",
            "https://user@/",
            "https://a.test/ b",
            "https://a.test/\" --flag",
            "https://a.test/'x",
            "https://a.test/\r\nx",
            "https://a.test/\u{0}",
            "mailto:",
        ] {
            assert_eq!(OpenableUrl::parse(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn a_secure_field_is_never_filled_through_the_clipboard() {
        let node = |secure| UiNode {
            ref_id: "@e1".into(),
            role: UiRole::TextField,
            name: "Field".into(),
            value: None,
            bounds: Rect::new(0, 0, 10, 10),
            enabled: true,
            focused: false,
            secure,
            actions: Vec::new(),
            children_count: 0,
            parent: None,
            depth: 0,
        };
        let paste = ActionCommand::PasteRef {
            target_ref: "@e1".into(),
            text: "s3cret".into(),
        };
        assert_eq!(
            keystrokes_for_secure_fields(&paste, Some(&node(true))).as_ref(),
            &ActionCommand::TypeRef {
                target_ref: "@e1".into(),
                text: "s3cret".into(),
            }
        );
        assert_eq!(
            keystrokes_for_secure_fields(&paste, Some(&node(false))).as_ref(),
            &paste
        );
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
        assert!(
            a.hash
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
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
        assert_eq!(
            secure_summary.get("secure").map(String::as_str),
            Some("true")
        );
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
    fn starfall_windows_block_only_when_another_processes_bar_would_swallow_the_click() {
        let window = |pid, owner: &str, bounds, layer, is_own| WindowInfo {
            pid,
            owner_name: owner.into(),
            title: String::new(),
            bounds,
            layer,
            is_target: false,
            is_own,
        };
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
        let bar = Rect::new(400, 900, 600, 80);
        let under_bar = Point { x: 500, y: 940 };
        let clear = Point { x: 500, y: 400 };
        let app = window(42, "Notes", Rect::new(0, 0, 1920, 1080), 0, false);

        for stack in [
            vec![window(7, "Starfall", bar, 25, true), app.clone()],
            vec![window(8, "starfall-overlay", bar, 101, false), app.clone()],
        ] {
            assert_eq!(blocked(&stack, 42, under_bar), None);
            assert_eq!(blocked_desktop_wide(&displays, &stack, under_bar), None);
        }

        for owner in ["Starfall", "starfall-hud"] {
            let stack = vec![window(9, owner, bar, 25, false), app.clone()];
            assert_eq!(blocked(&stack, 42, clear), None);
            assert_eq!(blocked_desktop_wide(&displays, &stack, clear), None);
            for refusal in [
                blocked(&stack, 42, under_bar),
                blocked_desktop_wide(&displays, &stack, under_bar),
            ] {
                let error = refusal.and_then(|o| o.error).unwrap();
                assert!(
                    error.contains("Starfall HUD bar") && error.contains(owner),
                    "{error}"
                );
            }
            assert_eq!(blocked(&stack, 9, under_bar), None);
        }

        for vault in ["1Password", "Bitwarden", "Keychain Access"] {
            let stack = vec![
                window(7, "Starfall", bar, 25, true),
                window(99, vault, Rect::new(300, 800, 900, 280), 0, false),
                app.clone(),
            ];
            for refusal in [
                blocked(&stack, 42, under_bar),
                blocked_desktop_wide(&displays, &stack, under_bar),
            ] {
                let error = refusal.and_then(|o| o.error).unwrap();
                assert!(error.contains(vault), "{error}");
            }
            assert!(inspect_point_excluded(&stack, under_bar, None));
        }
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
