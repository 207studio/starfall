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

#[derive(Clone, Debug, PartialEq, Eq)]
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

fn blocked(windows: &[WindowInfo], pid: u32, point: Point) -> Option<ExecOutcome> {
    match windows.iter().find(|w| contains(w.bounds, point)) {
        Some(w) if w.pid == pid => None,
        Some(w) => Some(ExecOutcome::refused(format!(
            "target occluded by {}",
            w.owner_name
        ))),
        None => Some(ExecOutcome::refused("point outside target window")),
    }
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
                OpenApp { app } | FocusApp { app } => {
                    let via = if matches!(cmd, OpenApp { .. }) {
                        "open_app"
                    } else {
                        "focus_app"
                    };
                    #[cfg(target_os = "linux")]
                    let launched = std::process::Command::new("gtk-launch")
                        .arg(app)
                        .status()
                        .or_else(|_| std::process::Command::new(app).spawn().map(|_| std::process::ExitStatus::default()));
                    #[cfg(target_os = "windows")]
                    let launched = std::process::Command::new("cmd")
                        .args(["/C", "start", "", app])
                        .status();
                    return match launched {
                        Ok(_) => {
                            let mut out = ExecOutcome::success(via, None);
                            out.observed.insert("app".into(), app.clone());
                            Ok(out)
                        }
                        Err(err) => Ok(ExecOutcome::refused(format!("failed to open {app}: {err}"))),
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
            let windows = self.windows(app)?;
            let w = target(&windows)?;
            ensure!(
                tree.is_none_or(|t| t.app_pid == w.pid),
                "target PID changed"
            );
            let mut path = points(cmd, node);
            let mut request =
                json!({"op":"input","pid":w.pid,"title":w.title,"action":cmd,"mode":mode});
            if let Some((index, n)) = resolved {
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
}
