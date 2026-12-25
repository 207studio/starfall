use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Debug)]
pub struct ScenarioConfig {
    pub app_name: String,
    pub window_title: String,
    pub pid: u32,
    pub display: DisplayInfo,
    pub window_bounds: Rect,
    pub latency_ms: u64,
    pub occluder: Option<WindowInfo>,
    pub focus_steal_after_step: Option<(usize, WindowInfo)>,
}

impl Default for ScenarioConfig {
    fn default() -> Self {
        Self {
            app_name: "ScenarioApp".into(),
            window_title: "Scenario".into(),
            pid: 1000,
            display: DisplayInfo::default(),
            window_bounds: Rect::new(40, 40, 1000, 680),
            latency_ms: 0,
            occluder: None,
            focus_steal_after_step: None,
        }
    }
}

struct ScenarioState {
    config: ScenarioConfig,
    revision: u64,
    nodes: Vec<UiNode>,
    history: Vec<ActionCommand>,
    injected_outcomes: VecDeque<ExecOutcome>,
    keys: Vec<String>,
    mouse: Option<MouseButton>,
    pointer: Option<Point>,
    focus_stolen: bool,
}

pub struct ScenarioBackend {
    state: Mutex<ScenarioState>,
    release_calls: AtomicUsize,
}

impl ScenarioBackend {
    pub fn new(config: ScenarioConfig, nodes: Vec<UiNode>) -> Self {
        Self {
            state: Mutex::new(ScenarioState {
                config,
                revision: 1,
                nodes,
                history: Vec::new(),
                injected_outcomes: VecDeque::new(),
                keys: Vec::new(),
                mouse: None,
                pointer: None,
                focus_stolen: false,
            }),
            release_calls: AtomicUsize::new(0),
        }
    }

    pub fn set_nodes(&self, nodes: Vec<UiNode>) {
        let mut s = self.state.lock().unwrap();
        s.nodes = nodes;
        s.revision += 1;
    }

    pub fn set_occluder(&self, occluder: Option<WindowInfo>) {
        let mut s = self.state.lock().unwrap();
        s.config.occluder = occluder;
        s.revision += 1;
    }

    pub fn set_latency_ms(&self, latency_ms: u64) {
        self.state.lock().unwrap().config.latency_ms = latency_ms;
    }

    pub fn push_outcome(&self, outcome: ExecOutcome) {
        self.state
            .lock()
            .unwrap()
            .injected_outcomes
            .push_back(outcome);
    }

    pub fn executed_actions(&self) -> Vec<ActionCommand> {
        self.state.lock().unwrap().history.clone()
    }

    pub fn held_inputs(&self) -> (Vec<String>, Option<MouseButton>) {
        let s = self.state.lock().unwrap();
        (s.keys.clone(), s.mouse)
    }

    pub fn release_calls(&self) -> usize {
        self.release_calls.load(Ordering::SeqCst)
    }

    fn windows_from(s: &ScenarioState, target_app: Option<&str>) -> Vec<WindowInfo> {
        let mut windows = Vec::new();
        if s.focus_stolen
            && let Some((_, thief)) = &s.config.focus_steal_after_step
        {
            let mut stolen = thief.clone();
            stolen.is_target = target_app.is_none_or(|a| stolen.owner_name.eq_ignore_ascii_case(a));
            windows.push(stolen);
        }
        if let Some(occluder) = &s.config.occluder {
            windows.push(occluder.clone());
        }
        let matches_target = target_app.is_none_or(|a| {
            s.config.app_name.eq_ignore_ascii_case(a)
                || s.config.window_title.eq_ignore_ascii_case(a)
                || a == s.config.pid.to_string()
        });
        windows.push(WindowInfo {
            pid: s.config.pid,
            owner_name: s.config.app_name.clone(),
            title: s.config.window_title.clone(),
            bounds: s.config.window_bounds,
            layer: 0,
            is_target: matches_target && !s.focus_stolen,
            is_own: false,
        });
        windows
    }
}

impl OsBackend for ScenarioBackend {
    fn os_name(&self) -> &'static str {
        "scenario"
    }

    fn check_permissions(&self, _prompt: bool) -> PermissionState {
        PermissionState {
            accessibility: true,
            screen_recording: true,
            input_monitoring: true,
            tier0_ax_ready: true,
            note: "Scenario backend".into(),
        }
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        Ok(vec![self.state.lock().unwrap().config.display.clone()])
    }

    fn windows(&self, target_app: Option<&str>) -> Result<Vec<WindowInfo>> {
        let s = self.state.lock().unwrap();
        Ok(Self::windows_from(&s, target_app))
    }

    fn capture_tree(&self, target_app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
        let s = self.state.lock().unwrap();
        let windows = Self::windows_from(&s, target_app);
        let win = target(&windows)?;
        let mut nodes = if win.pid == s.config.pid {
            s.nodes.clone()
        } else {
            Vec::new()
        };
        nodes.truncate(limit(max_nodes));
        snapshot(
            win,
            s.config.display.clone(),
            nodes,
            s.revision,
            s.revision as i64,
        )
    }

    fn capture_screen(
        &self,
        display_id: Option<u32>,
        exclude_bundle_ids: &[String],
    ) -> Result<RawFrame> {
        let s = self.state.lock().unwrap();
        let display = s.config.display.clone();
        ensure!(
            display_id.is_none_or(|id| id == display.id),
            "unknown display"
        );
        let px_count = (display.width_px as usize) * (display.height_px as usize);
        let mut frame = RawFrame::new(
            display,
            [40, 40, 44, 255].repeat(px_count),
            s.revision as i64,
        )?;
        frame.fill(s.config.window_bounds, [235, 235, 235, 255]);
        for node in &s.nodes {
            frame.fill(node.bounds, [255, 255, 255, 255]);
        }
        for w in Self::windows_from(&s, None) {
            if w.pid != s.config.pid {
                frame.fill(w.bounds, [60, 75, 95, 255]);
            }
            if excluded(&w.owner_name, exclude_bundle_ids) {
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
        target_app: Option<&str>,
    ) -> Result<ExecOutcome> {
        let latency = self.state.lock().unwrap().config.latency_ms;
        if latency > 0 && mode != InputMode::DryRun {
            std::thread::sleep(std::time::Duration::from_millis(latency));
        }
        let node = node_for(cmd, tree)?.map(|(_, n)| n);
        if let Some(out) = ExecOutcome::local(cmd, mode, node) {
            return Ok(out);
        }
        let mut s = self.state.lock().unwrap();
        s.history.push(cmd.clone());
        let step_num = s.history.len();
        if let Some((after, _)) = &s.config.focus_steal_after_step
            && step_num >= *after
        {
            s.focus_stolen = true;
        }
        if let Some(injected) = s.injected_outcomes.pop_front() {
            s.revision += 1;
            return Ok(injected);
        }
        let windows = Self::windows_from(&s, target_app);
        let win = target(&windows)?;
        let pid = win.pid;
        ensure!(tree.is_none_or(|t| t.app_pid == pid), "target PID changed");
        let pts = points(cmd, node);
        if mode == InputMode::Drive {
            for &p in &pts {
                if let Some(out) = blocked(&windows, pid, p) {
                    return Ok(out);
                }
            }
        }
        match cmd {
            ActionCommand::TypeRef { target_ref, text }
            | ActionCommand::PasteRef { target_ref, text } => {
                if let Some(n) = s.nodes.iter_mut().find(|n| n.ref_id == *target_ref) {
                    n.value = Some(text.clone());
                    n.focused = true;
                }
            }
            ActionCommand::FocusRef { target_ref } => {
                for n in &mut s.nodes {
                    n.focused = n.ref_id == *target_ref;
                }
            }
            ActionCommand::Hold { key } => s.keys.push(key.clone()),
            ActionCommand::Release { key } => s.keys.retain(|k| k != key),
            ActionCommand::HoldMouse { button } => s.mouse = Some(*button),
            ActionCommand::ReleaseMouse => s.mouse = None,
            _ => {}
        }
        s.pointer = pts.last().copied().or(s.pointer);
        s.revision += 1;
        let (via, rung) = match (mode, cmd) {
            (InputMode::Drive, _) => ("hid", Some(sf_protocol::Rung::Hid)),
            (_, ActionCommand::ClickRef { .. }) => ("AXPress", Some(sf_protocol::Rung::AxAction)),
            (_, ActionCommand::FocusRef { .. }) => {
                ("AXFocus", Some(sf_protocol::Rung::AxAttribute))
            }
            (_, ActionCommand::TypeRef { .. } | ActionCommand::PasteRef { .. }) => {
                ("AXValue", Some(sf_protocol::Rung::AxAttribute))
            }
            _ => ("post_to_pid", Some(sf_protocol::Rung::PostToPid)),
        };
        Ok(ExecOutcome::confirmed(via, rung, s.pointer))
    }

    fn window_positions_are_known(&self) -> bool {
        true
    }

    fn keyboard_focus(&self) -> Result<WindowInfo> {
        let s = self.state.lock().unwrap();
        Self::windows_from(&s, None)
            .into_iter()
            .find(|w| w.is_target)
            .context("keyboard focus is unavailable")
    }

    fn cursor_point(&self) -> Result<Point> {
        let s = self.state.lock().unwrap();
        Ok(s.pointer.unwrap_or(s.config.window_bounds.center()))
    }

    fn release_all(&self) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.keys.clear();
        s.mouse = None;
        self.release_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn fast_window_probe(&self, target_app: Option<&str>) -> Option<WindowProbe> {
        let s = self.state.lock().unwrap();
        let windows = Self::windows_from(&s, target_app);
        let front = windows.first()?;
        Some(WindowProbe {
            frontmost_pid: front.pid,
            visible_count: windows.len(),
            frontmost_bounds: front.bounds,
        })
    }

    fn inspect_point(
        &self,
        point: Point,
        _target_app: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        let s = self.state.lock().unwrap();
        s.nodes
            .iter()
            .rev()
            .find(|n| n.bounds.contains(point))
            .cloned()
            .map(sanitized_inspect_summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_protocol::{DispatchOutcome, Rung};

    fn sample_nodes() -> Vec<UiNode> {
        vec![
            UiNode {
                ref_id: "@e1".into(),
                role: UiRole::Window,
                name: "Scenario".into(),
                value: None,
                bounds: Rect::new(40, 40, 1000, 680),
                enabled: true,
                focused: false,
                secure: false,
                actions: vec![],
                children_count: 1,
                parent: None,
                depth: 0,
            },
            UiNode {
                ref_id: "@e2".into(),
                role: UiRole::Button,
                name: "Submit".into(),
                value: None,
                bounds: Rect::new(100, 100, 120, 40),
                enabled: true,
                focused: false,
                secure: false,
                actions: vec!["AXPress".into()],
                children_count: 0,
                parent: Some(0),
                depth: 1,
            },
        ]
    }

    #[test]
    fn scenario_backend_supports_occlusion_focus_steal_and_injected_unknown_outcome() {
        let cfg = ScenarioConfig {
            focus_steal_after_step: Some((
                2,
                WindowInfo {
                    pid: 9999,
                    owner_name: "Stealer".into(),
                    title: "Popup".into(),
                    bounds: Rect::new(0, 0, 500, 500),
                    layer: 0,
                    is_target: false,
                    is_own: false,
                },
            )),
            ..Default::default()
        };
        let backend = ScenarioBackend::new(cfg, sample_nodes());
        let tree = backend.capture_tree(None, 0).unwrap();
        assert_eq!(tree.nodes[1].parent, Some(0));
        assert_eq!(tree.nodes[1].depth, 1);

        backend.push_outcome(ExecOutcome::unknown_after_dispatch(
            "AXPress",
            Some(Rung::AxAction),
            "connection lost after send",
        ));
        let out = backend
            .execute(
                &ActionCommand::ClickRef {
                    target_ref: "@e2".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                InputMode::Background,
                Some(&tree),
                None,
            )
            .unwrap();
        assert!(!out.ok);
        assert!(out.outcome.is_unknown_after_dispatch());
        assert!(!out.outcome.may_retry());
        assert_eq!(out.outcome.rung(), Some(Rung::AxAction));

        let err = backend.execute(
            &ActionCommand::ClickRef {
                target_ref: "@e2".into(),
                button: MouseButton::Left,
                count: 1,
            },
            InputMode::Background,
            Some(&tree),
            None,
        );
        assert!(err.is_err());
        assert_eq!(backend.fast_window_probe(None).unwrap().frontmost_pid, 9999);
        assert!(matches!(
            ExecOutcome::confirmed("AXPress", Some(Rung::AxAction), None).outcome,
            DispatchOutcome::Confirmed {
                rung: Some(Rung::AxAction)
            }
        ));
    }
}
