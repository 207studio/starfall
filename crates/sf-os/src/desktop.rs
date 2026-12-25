use super::*;
#[cfg(target_os = "linux")]
use crate::linux as platform;
#[cfg(target_os = "windows")]
use crate::windows as platform;
use platform::{invoke, launch_app, open_url, window_positions_are_known};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

fn read<T: serde::de::DeserializeOwned>(request: Value) -> Result<T> {
    Ok(serde_json::from_slice(&invoke(request)?)?)
}

fn area_to_black_out(window: Rect, whole_display: Rect, positions_known: bool) -> Rect {
    if positions_known {
        window
    } else {
        whole_display
    }
}

fn focus_outcome(app: &str, moved: Result<bool>) -> Result<ExecOutcome> {
    if !moved? {
        return Ok(ExecOutcome::refused(format!("failed to focus {app}")));
    }
    let mut out = ExecOutcome::success("focus_app", None);
    out.observed.insert("app".into(), app.into());
    Ok(out)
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
        let displays = self.displays()?;
        let d = displays
            .iter()
            .find(|d| display_rect(d).contains(w.bounds.center()))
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
        let positions_known = window_positions_are_known();
        let whole_display = display_rect(&d);
        let mut frame = RawFrame::new(d, data, now())?;
        for w in windows.into_iter().chain(self.windows(None)?) {
            if excluded(&w.owner_name, ids) {
                frame.fill(
                    area_to_black_out(w.bounds, whole_display, positions_known),
                    [0, 0, 0, 255],
                );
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
        let cmd = keystrokes_for_secure_fields(cmd, node);
        let cmd = cmd.as_ref();
        match cmd {
            OpenApp { app } => {
                return match launch_app(app) {
                    Ok(()) => {
                        let mut out = ExecOutcome::success("open_app", None);
                        out.observed.insert("app".into(), app.clone());
                        Ok(out)
                    }
                    Err(err) => Ok(ExecOutcome::refused(format!("failed to open {app}: {err}"))),
                };
            }
            FocusApp { app } => {
                if app.trim().is_empty() {
                    return Ok(ExecOutcome::refused("application name is empty"));
                }
                return focus_outcome(app, read(json!({"op":"focus_app","app":app})));
            }
            OpenUrl { url } => {
                let Some(url) = OpenableUrl::parse(url) else {
                    return Ok(ExecOutcome::refused(
                        "http, https, mailto 주소만 열 수 있어요",
                    ));
                };
                return match open_url(&url) {
                    Ok(()) => {
                        let mut out = ExecOutcome::success("open_url", None);
                        out.observed.insert("url".into(), url.as_str().into());
                        Ok(out)
                    }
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
            "entry": TextEntry::for_node(node),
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
                if (path.is_empty() || matches!(cmd, TypeRef { .. } | PasteRef { .. }))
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
    fn window_positions_are_known(&self) -> bool {
        window_positions_are_known()
    }
    fn keyboard_focus(&self) -> Result<WindowInfo> {
        self.windows(None)?
            .into_iter()
            .find(|w| w.is_target)
            .context("keyboard focus is unavailable")
    }
    fn cursor_point(&self) -> Result<Point> {
        ensure!(
            window_positions_are_known(),
            "cursor position is unavailable"
        );
        read(json!({"op":"cursor"}))
    }
    fn capability_probes(&self) -> Vec<CapabilityProbe> {
        platform::capability_probes()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_focus_is_refused_and_a_bridge_error_stays_an_error() -> Result<()> {
        assert!(focus_outcome("Editor", Ok(true))?.ok);
        let refused = focus_outcome("Editor", Ok(false))?;
        assert!(!refused.ok && refused.via == "blocked");
        assert!(focus_outcome("Editor", Err(anyhow::anyhow!("no bridge"))).is_err());
        Ok(())
    }

    #[test]
    fn an_excluded_window_of_unknown_position_blacks_out_the_whole_display() {
        let window = Rect::new(0, 0, 400, 300);
        let display = Rect::new(1920, 0, 2560, 1440);
        assert_eq!(area_to_black_out(window, display, true), window);
        assert_eq!(area_to_black_out(window, display, false), display);
    }
}
