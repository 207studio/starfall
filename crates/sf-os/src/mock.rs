use super::*;
use ActionCommand::*;
use sf_protocol::Key;

#[derive(Default)]
struct State {
    revision: u64,
    query: String,
    focused: Option<usize>,
    searched: bool,
    occluded: bool,
    history: Vec<ActionCommand>,
    keys: Vec<String>,
    mouse: Option<MouseButton>,
    pointer: Option<Point>,
    positions_unknown: bool,
    keyboard_focus: Option<WindowInfo>,
}

#[derive(Default)]
pub struct MockOsBackend {
    state: Mutex<State>,
}

const APP: Rect = Rect::new(80, 60, 1000, 680);
const FIELDS: [(UiRole, &str, Rect); 4] = [
    (UiRole::SearchField, "Search", Rect::new(120, 110, 500, 40)),
    (UiRole::Button, "Search", Rect::new(640, 110, 120, 40)),
    (UiRole::TextField, "Password", Rect::new(120, 170, 500, 40)),
    (UiRole::List, "Results", Rect::new(120, 240, 900, 420)),
];

impl State {
    fn windows(&self, app: Option<&str>) -> Vec<WindowInfo> {
        let directory = app.is_none_or(|name| {
            ["Directory", "Contacts", "Directory/Contacts", "42"]
                .iter()
                .any(|a| name.eq_ignore_ascii_case(a))
        });
        let mut windows = Vec::new();
        if self.occluded {
            windows.push(WindowInfo {
                pid: 77,
                owner_name: "Overlay".into(),
                title: "Overlay".into(),
                bounds: Rect::new(300, 90, 500, 80),
                layer: 1,
                is_target: false,
                is_own: false,
            });
        }
        windows.push(WindowInfo {
            pid: 42,
            owner_name: "Directory".into(),
            title: "Contacts".into(),
            bounds: APP,
            layer: 0,
            is_target: directory,
            is_own: false,
        });
        windows
    }

    fn nodes(&self) -> Vec<UiNode> {
        FIELDS
            .iter()
            .enumerate()
            .map(|(i, &(role, name, bounds))| UiNode {
                ref_id: format!("@e{}", i + 1),
                role,
                name: name.into(),
                bounds,
                enabled: true,
                focused: self.focused == Some(i),
                secure: i == 2,
                value: match i {
                    0 => Some(self.query.clone()),
                    3 if self.searched => Some(format!("Results for {}", self.query)),
                    _ => None,
                },
                actions: match i {
                    0 | 2 => vec!["AXFocus".into(), "AXValue".into()],
                    1 => vec!["AXPress".into()],
                    _ => vec![],
                },
                children_count: u32::from(i == 3 && self.searched),
                parent: None,
                depth: 0,
            })
            .collect()
    }
}

impl MockOsBackend {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_occluder(visible: bool) -> Self {
        let backend = Self::new();
        backend.set_occluder(visible);
        backend
    }
    pub fn set_occluder(&self, visible: bool) {
        self.state.lock().unwrap().occluded = visible;
    }
    pub fn set_window_positions_known(&self, known: bool) {
        self.state.lock().unwrap().positions_unknown = !known;
    }
    pub fn set_keyboard_focus(&self, window: Option<WindowInfo>) {
        self.state.lock().unwrap().keyboard_focus = window;
    }
    pub fn executed_actions(&self) -> Vec<ActionCommand> {
        self.state.lock().unwrap().history.clone()
    }
    pub fn held_inputs(&self) -> (Vec<String>, Option<MouseButton>) {
        let state = self.state.lock().unwrap();
        (state.keys.clone(), state.mouse)
    }
}

impl OsBackend for MockOsBackend {
    fn os_name(&self) -> &'static str {
        "mock"
    }
    fn check_permissions(&self, _: bool) -> PermissionState {
        PermissionState {
            accessibility: true,
            screen_recording: true,
            input_monitoring: true,
            tier0_ax_ready: true,
            note: "Simulated desktop".into(),
        }
    }
    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        Ok(vec![DisplayInfo::default()])
    }
    fn windows(&self, app: Option<&str>) -> Result<Vec<WindowInfo>> {
        Ok(self.state.lock().unwrap().windows(app))
    }
    fn capture_tree(&self, app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
        let s = self.state.lock().unwrap();
        let mut nodes = s.nodes();
        nodes.truncate(limit(max_nodes));
        snapshot(
            target(&s.windows(app))?,
            DisplayInfo::default(),
            nodes,
            s.revision,
            s.revision as i64,
        )
    }
    fn capture_screen(&self, display_id: Option<u32>, ids: &[String]) -> Result<RawFrame> {
        ensure!(display_id.unwrap_or(0) == 0, "unknown display");
        let s = self.state.lock().unwrap();
        let mut frame = RawFrame::new(
            DisplayInfo::default(),
            [38, 31, 25, 255].repeat(1280 * 800),
            s.revision as i64,
        )?;
        frame.fill(APP, [234, 234, 234, 255]);
        for (i, (_, _, rect)) in FIELDS.iter().enumerate() {
            let shade = if s.focused == Some(i) { 180 } else { 255 };
            frame.fill(*rect, [255, shade, shade, 255]);
        }
        frame.fill(
            Rect::new(122, 112, (s.query.chars().count().min(55) * 8) as u32, 12),
            [48, 42, 36, 255],
        );
        if s.searched {
            frame.fill(Rect::new(130, 250, 300, 30), [180, 170, 160, 255]);
        }
        frame.fill(
            Rect::new(90, 70, 18, 12),
            [s.revision as u8, (s.revision >> 8) as u8, 110, 255],
        );
        let windows = s.windows(None);
        if s.occluded {
            frame.fill(windows[0].bounds, [53, 68, 90, 255]);
        }
        for w in windows {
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
        let node = node_for(cmd, tree)?.map(|(_, n)| n);
        if let Some(out) = ExecOutcome::local(cmd, mode, node) {
            return Ok(out);
        }
        match cmd {
            OpenApp { app } => {
                let mut s = self.state.lock().unwrap();
                s.history.push(cmd.clone());
                s.revision += 1;
                let mut out = ExecOutcome::success("open_app", None);
                out.observed.insert("app".into(), app.clone());
                return Ok(out);
            }
            FocusApp { app } => {
                let mut s = self.state.lock().unwrap();
                s.history.push(cmd.clone());
                s.revision += 1;
                let mut out = ExecOutcome::success("focus_app", None);
                out.observed.insert("app".into(), app.clone());
                return Ok(out);
            }
            OpenUrl { url } => {
                let mut s = self.state.lock().unwrap();
                s.history.push(cmd.clone());
                s.revision += 1;
                let mut out = ExecOutcome::success("open_url", None);
                out.observed.insert("url".into(), url.clone());
                return Ok(out);
            }
            _ => {}
        }
        let mut s = self.state.lock().unwrap();
        let windows = s.windows(app);
        let pid = target(&windows)?.pid;
        let mut path = points(cmd, node);
        ensure!(tree.is_none_or(|t| t.app_pid == pid), "target PID changed");
        if let Some(n) = node {
            ensure!(
                s.nodes().iter().any(|live| same_node(live, n)),
                "stale reference"
            );
        }
        if matches!(cmd, HoldMouse { .. }) {
            path.push(s.pointer.unwrap_or(APP.center()));
        }
        if mode == InputMode::Drive {
            for &p in &path {
                if let Some(out) = blocked(&windows, pid, p) {
                    return Ok(out);
                }
            }
        }
        let point = path.last().copied();
        let hit = point.and_then(|p| FIELDS.iter().position(|(_, _, r)| r.contains(p)));
        let via = match (mode, cmd) {
            (InputMode::Drive, _) => "hid",
            (
                _,
                ClickRef {
                    button: MouseButton::Left,
                    count: 1,
                    ..
                },
            ) if hit == Some(1) => "AXPress",
            (_, FocusRef { .. }) => "AXFocus",
            (_, TypeRef { .. } | PasteRef { .. }) => "AXValue",
            _ => "post_to_pid",
        };
        match cmd {
            ClickRef { .. } | Click { .. } | DoubleClick { .. } | FocusRef { .. } => {
                s.focused = hit;
                if hit == Some(1) && !matches!(cmd, FocusRef { .. }) {
                    s.searched = true;
                }
            }
            TypeRef { text, .. } | PasteRef { text, .. } => {
                s.focused = hit;
                if hit == Some(0) {
                    s.query.clone_from(text);
                    s.searched = false;
                }
            }
            Type { text } | Paste { text } if s.focused == Some(0) => {
                s.query.push_str(text);
                s.searched = false;
            }
            Press { keys } if s.focused == Some(0) => {
                for key in keys {
                    match Key::parse(key) {
                        Some(Key::Enter) => s.searched = true,
                        Some(Key::Backspace) => {
                            s.query.pop();
                            s.searched = false;
                        }
                        _ => {}
                    }
                }
            }
            Hold { key } if !s.keys.contains(key) => s.keys.push(key.clone()),
            Release { key } => s.keys.retain(|k| k != key),
            HoldMouse { button } => s.mouse = Some(*button),
            ReleaseMouse => s.mouse = None,
            _ => {}
        }
        if mode == InputMode::Drive && point.is_some() {
            s.pointer = point;
        }
        let record = match cmd {
            TypeRef { .. } | PasteRef { .. } if hit == Some(2) => cmd.redacted(),
            Type { .. } | Paste { .. } if s.focused == Some(2) => cmd.redacted(),
            Press { .. } if s.focused == Some(2) => Press {
                keys: vec!["[redacted]".into()],
            },
            _ => cmd.clone(),
        };
        s.history.push(record);
        s.revision += 1;
        Ok(ExecOutcome::success(via, point))
    }
    fn release_all(&self) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.keys.clear();
        s.mouse = None;
        Ok(())
    }
    fn window_positions_are_known(&self) -> bool {
        !self.state.lock().unwrap().positions_unknown
    }
    fn keyboard_focus(&self) -> Result<WindowInfo> {
        let s = self.state.lock().unwrap();
        s.keyboard_focus
            .clone()
            .or_else(|| s.windows(None).into_iter().find(|w| w.is_target))
            .context("keyboard focus is unavailable")
    }
    fn cursor_point(&self) -> Result<Point> {
        Ok(self.state.lock().unwrap().pointer.unwrap_or(APP.center()))
    }
    fn fast_window_probe(&self, target_app: Option<&str>) -> Option<WindowProbe> {
        let windows = self.windows(target_app).ok()?;
        let mut visible = windows
            .iter()
            .filter(|w| w.bounds.area() > 0 && !w.owner_name.is_empty());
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
        let s = self.state.lock().unwrap();
        let windows = s.windows(target_app);
        target(&windows).ok()?;
        let node = s
            .nodes()
            .into_iter()
            .filter(|n| n.bounds.contains(point))
            .min_by_key(|n| n.bounds.area())?;
        Some(inspect_summary(&node))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InputMode::*;
    fn search() -> ActionCommand {
        ClickRef {
            target_ref: "@e2".into(),
            button: MouseButton::Left,
            count: 1,
        }
    }

    #[test]
    fn live_destination_state_is_readable_and_configurable() -> Result<()> {
        let os = MockOsBackend::new();
        assert!(os.window_positions_are_known());
        assert_eq!(os.keyboard_focus()?.owner_name, "Directory");
        assert_eq!(os.cursor_point()?, APP.center());
        os.execute(&ActionCommand::Move { x: 200, y: 300 }, Drive, None, None)?;
        assert_eq!(os.cursor_point()?, Point { x: 200, y: 300 });
        let mut thief = os.keyboard_focus()?;
        thief.owner_name = "1Password".into();
        os.set_keyboard_focus(Some(thief));
        assert_eq!(os.keyboard_focus()?.owner_name, "1Password");
        os.set_window_positions_known(false);
        assert!(!os.window_positions_are_known());
        Ok(())
    }

    #[test]
    fn dry_run_resolves_without_effects() -> Result<()> {
        let os = MockOsBackend::new();
        let t = os.capture_tree(Some("Contacts"), 0)?;
        let before = os.capture_screen(None, &[])?;
        let out = os.execute(&search(), DryRun, Some(&t), None)?;
        assert_eq!(out.cursor, Some(t.nodes[1].bounds.center()));
        assert_eq!(out.via, "dry_run");
        assert_eq!(out.observed["ref"], "@e2");
        assert!(os.execute(&search(), DryRun, None, None).is_err());
        assert_eq!(os.capture_tree(None, 0)?, t);
        assert_eq!(before, os.capture_screen(None, &[])?);
        assert!(os.executed_actions().is_empty());
        Ok(())
    }

    #[test]
    fn background_uses_semantic_actions_behind_overlay() -> Result<()> {
        let os = MockOsBackend::with_occluder(true);
        let t = os.capture_tree(None, 0)?;
        assert_eq!(t.nodes.len(), 4);
        let before = os.capture_screen(None, &[])?;
        let run = |cmd| os.execute(&cmd, Background, Some(&t), Some("Directory"));
        assert_eq!(
            run(FocusRef {
                target_ref: "@e1".into()
            })?
            .via,
            "AXFocus"
        );
        assert_eq!(
            run(TypeRef {
                target_ref: "@e1".into(),
                text: "Ada".into()
            })?
            .via,
            "AXValue"
        );
        assert_eq!(run(search())?.via, "AXPress");
        let after = os.capture_tree(None, 0)?;
        assert_eq!(after.nodes[0].value.as_deref(), Some("Ada"));
        assert_eq!(after.nodes[3].value.as_deref(), Some("Results for Ada"));
        assert_ne!(after.hash, t.hash);
        assert_ne!(before.bgra, os.capture_screen(None, &[])?.bgra);
        assert_eq!(os.executed_actions().len(), 3);
        Ok(())
    }

    #[test]
    fn drive_checks_frontmost_at_each_endpoint() -> Result<()> {
        let os = MockOsBackend::with_occluder(true);
        let t = os.capture_tree(None, 2)?;
        let run = |cmd| os.execute(&cmd, Drive, Some(&t), None);
        assert_eq!(t.nodes.len(), 2);
        let out = run(search())?;
        assert!(!out.ok && out.error.unwrap().contains("occluded"));
        assert!(
            !run(Drag {
                x1: 150,
                y1: 180,
                x2: 400,
                y2: 130
            })?
            .ok
        );
        assert!(!run(Move { x: 10, y: 10 })?.ok);
        assert!(os.executed_actions().is_empty());
        os.set_occluder(false);
        assert!(run(search())?.ok);
        assert_eq!(os.executed_actions(), vec![search()]);
        Ok(())
    }

    #[test]
    fn password_is_absent_from_snapshot_and_history() -> Result<()> {
        let os = MockOsBackend::default();
        let t = os.capture_tree(None, 0)?;
        let secret = "never-log-me";
        for cmd in [
            TypeRef {
                target_ref: "@e3".into(),
                text: secret.into(),
            },
            Type {
                text: secret.into(),
            },
            PasteRef {
                target_ref: "@e3".into(),
                text: secret.into(),
            },
            Paste {
                text: secret.into(),
            },
        ] {
            let out = os.execute(&cmd, Background, Some(&t), None)?;
            assert!(out.ok && !format!("{out:?}").contains(secret));
        }
        let after = os.capture_tree(None, 0)?;
        assert!(after.nodes[2].secure && after.nodes[2].value.is_none());
        assert!(!format!("{after:?}{:?}", os.executed_actions()).contains(secret));
        Ok(())
    }

    #[test]
    fn paste_writes_text_like_typing_and_needs_a_text_input() -> Result<()> {
        let os = MockOsBackend::new();
        let t = os.capture_tree(None, 0)?;
        let pasted = PasteRef {
            target_ref: "@e1".into(),
            text: "Ada ".into(),
        };
        assert!(os.execute(&pasted, Drive, Some(&t), None)?.ok);
        let t = os.capture_tree(None, 0)?;
        let more = Paste {
            text: "Lovelace".into(),
        };
        assert!(os.execute(&more, Drive, Some(&t), None)?.ok);
        assert_eq!(
            os.capture_tree(None, 0)?.nodes[0].value.as_deref(),
            Some("Ada Lovelace")
        );
        let into_button = PasteRef {
            target_ref: "@e2".into(),
            text: "x".into(),
        };
        let t = os.capture_tree(None, 0)?;
        assert!(os.execute(&into_button, Drive, Some(&t), None).is_err());
        Ok(())
    }

    #[test]
    fn stale_unknown_and_ambiguous_references_cannot_dispatch() -> Result<()> {
        let os = MockOsBackend::new();
        let t = os.capture_tree(None, 0)?;
        for mode in [Drive, Background] {
            let run = |tree| os.execute(&search(), mode, Some(tree), None);
            let mut stale = t.clone();
            stale.nodes[1].bounds.x += 10;
            assert!(run(&stale).is_err());
            let mut wrong_pid = t.clone();
            wrong_pid.app_pid += 1;
            assert!(run(&wrong_pid).is_err());
            let mut duplicate = t.clone();
            duplicate.nodes[0].ref_id = "@e2".into();
            assert!(run(&duplicate).is_err());
            assert!(run(&os.capture_tree(None, 1)?).is_err());
            assert!(
                os.execute(&search(), mode, Some(&t), Some("Missing"))
                    .is_err()
            );
        }
        assert_eq!(os.capture_tree(None, 0)?, t);
        assert!(os.executed_actions().is_empty());
        Ok(())
    }

    #[test]
    fn background_pointer_does_not_change_drive_position() -> Result<()> {
        let os = MockOsBackend::with_occluder(true);
        let out = os.execute(&Move { x: 400, y: 120 }, Background, None, None)?;
        assert_eq!(out.via, "post_to_pid");
        let hold = HoldMouse {
            button: MouseButton::Middle,
        };
        assert!(os.execute(&hold, Drive, None, None)?.ok);
        assert!(os.execute(&ReleaseMouse, DryRun, None, None)?.ok);
        assert_eq!(os.held_inputs().1, Some(MouseButton::Middle));
        assert!(os.execute(&ReleaseMouse, Drive, None, None)?.ok);
        assert_eq!(os.held_inputs().1, None);
        Ok(())
    }

    #[test]
    fn release_all_is_idempotent() -> Result<()> {
        let os = MockOsBackend::new();
        for cmd in [
            Hold {
                key: "shift".into(),
            },
            HoldMouse {
                button: MouseButton::Right,
            },
        ] {
            assert!(os.execute(&cmd, Drive, None, None)?.ok);
        }
        assert_eq!(
            os.held_inputs(),
            (vec!["shift".into()], Some(MouseButton::Right))
        );
        os.release_all()?;
        os.release_all()?;
        assert_eq!(os.held_inputs(), (vec![], None));
        Ok(())
    }

    #[test]
    fn masks_are_clipped_scaled_and_opaque() -> Result<()> {
        let d = DisplayInfo {
            width_px: 8,
            height_px: 4,
            width_pt: 4.,
            height_pt: 2.,
            scale_factor: 2.,
            origin_x: -4,
            ..Default::default()
        };
        let mut frame = RawFrame::new(d, vec![100; 128], 0)?;
        frame.fill(Rect::new(-5, -1, 2, 2), [0, 0, 0, 255]);
        for (i, pixel) in frame.bgra.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(
                pixel,
                if i % 8 < 2 && i < 16 {
                    &[0, 0, 0, 255]
                } else {
                    &[100; 4]
                }
            );
        }
        for name in ["1Password 8", "Keychain Access", "com.bitwarden.desktop"] {
            assert!(excluded(name, &[]));
        }
        let os = MockOsBackend::new();
        let masked = os.capture_screen(None, &["Directory".into()])?;
        let offset = 100 * masked.bytes_per_row + 100 * 4;
        assert_eq!(&masked.bgra[offset..offset + 4], &[0, 0, 0, 255]);
        Ok(())
    }

    #[test]
    fn fast_window_probe_detects_occlusion_and_window_count_changes() {
        let os = MockOsBackend::new();
        let initial = os.fast_window_probe(None).expect("initial probe");
        assert_eq!(initial.frontmost_pid, 42);
        assert_eq!(initial.visible_count, 1);
        assert_eq!(initial.frontmost_bounds, APP);

        os.set_occluder(true);
        let occluded = os
            .fast_window_probe(Some("Directory"))
            .expect("occluded probe");
        assert_ne!(occluded, initial);
        assert_eq!(occluded.frontmost_pid, 77);
        assert_eq!(occluded.visible_count, 2);
        assert_eq!(occluded.frontmost_bounds, Rect::new(300, 90, 500, 80));

        os.set_occluder(false);
        assert_eq!(os.fast_window_probe(None), Some(initial));
    }

    #[test]
    fn inspect_point_hits_node_and_redacts_secure_fields() -> Result<()> {
        let os = MockOsBackend::new();
        let tree = os.capture_tree(None, 0)?;
        let secret = "super-secret-pass";
        os.execute(
            &TypeRef {
                target_ref: "@e1".into(),
                text: "Ada".into(),
            },
            Background,
            Some(&tree),
            None,
        )?;
        os.execute(
            &TypeRef {
                target_ref: "@e3".into(),
                text: secret.into(),
            },
            Background,
            Some(&tree),
            None,
        )?;

        let search = os
            .inspect_point(FIELDS[0].2.center(), Some("Directory"))
            .expect("search field hit");
        assert_eq!(search.get("ref").map(String::as_str), Some("@e1"));
        assert_eq!(search.get("role").map(String::as_str), Some("search"));
        assert_eq!(search.get("name").map(String::as_str), Some("Search"));
        assert_eq!(search.get("value").map(String::as_str), Some("Ada"));
        assert!(search.contains_key("bounds"));

        let password = os
            .inspect_point(FIELDS[2].2.center(), None)
            .expect("password field hit");
        assert_eq!(password.get("ref").map(String::as_str), Some("@e3"));
        assert_eq!(password.get("role").map(String::as_str), Some("input"));
        assert_eq!(password.get("name").map(String::as_str), Some("Password"));
        assert_eq!(password.get("value"), None);
        assert_eq!(password.get("secure").map(String::as_str), Some("true"));
        assert!(!format!("{password:?}").contains(secret));

        assert_eq!(os.inspect_point(Point { x: 0, y: 0 }, None), None);
        assert_eq!(
            os.inspect_point(FIELDS[0].2.center(), Some("Missing")),
            None
        );
        Ok(())
    }
}
