use crate::{
    latch::{LatchAdmit, LatchStore},
    lease::{DesktopLease, is_main_computer},
    policy::{AllowAllSurfacePolicy, PolicyBackend, SurfacePolicy},
};
use anyhow::{Result, bail, ensure};
use sf_os::{CapabilityProbe, ExecOutcome, OsBackend, RawFrame, WindowInfo, WindowProbe};
use sf_protocol::{
    ActionCommand, DispatchOutcome, DisplayInfo, InputMode, MouseButton, PermissionState, Point,
    UiTreeSnapshot,
};
use sf_safety::{HeldState, KillSwitch};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};

const REMOTE_BRIDGE_UNAVAILABLE: &str = "remote_computer_bridge_unavailable";

fn retrack(held: &mut HeldState, releases: Vec<ActionCommand>, button: Option<MouseButton>) {
    for release in releases.into_iter().rev() {
        match (release, button) {
            (ActionCommand::Release { key }, _) => held.track(&ActionCommand::Hold { key }),
            (ActionCommand::ReleaseMouse, Some(button)) => {
                held.track(&ActionCommand::HoldMouse { button });
            }
            _ => {}
        }
    }
}

fn holds_input(held: &mut HeldState, cmd: &ActionCommand) -> bool {
    match cmd {
        ActionCommand::ReleaseMouse => held.held_mouse().is_some(),
        ActionCommand::Release { key } => {
            let button = held.held_mouse();
            let releases = held.drain_release_commands();
            let found = releases.iter().any(
                |own| matches!(own, ActionCommand::Release { key: k } if k.eq_ignore_ascii_case(key)),
            );
            retrack(held, releases, button);
            found
        }
        _ => false,
    }
}

pub struct ScopedOsBackend {
    session_id: String,
    computer_id: String,
    guard: PolicyBackend,
    lease: DesktopLease,
    killswitch: Option<Arc<KillSwitch>>,
    latch: Option<(Arc<dyn LatchStore>, String)>,
    held: Mutex<HeldState>,
}

impl ScopedOsBackend {
    pub fn new(
        session_id: impl Into<String>,
        computer_id: impl Into<String>,
        inner: Arc<dyn OsBackend>,
        lease: DesktopLease,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            computer_id: computer_id.into(),
            guard: PolicyBackend::new(inner, Arc::new(AllowAllSurfacePolicy)),
            lease,
            killswitch: None,
            latch: None,
            held: Mutex::default(),
        }
    }

    pub fn with_surface_policy(mut self, policy: Arc<dyn SurfacePolicy>) -> Self {
        self.guard.policy = policy;
        self
    }

    pub fn with_killswitch(mut self, killswitch: Arc<KillSwitch>) -> Self {
        self.killswitch = Some(killswitch);
        self
    }

    pub fn with_latch(mut self, store: Arc<dyn LatchStore>, actor_id: impl Into<String>) -> Self {
        self.latch = Some((store, actor_id.into()));
        self
    }

    fn held(&self) -> MutexGuard<'_, HeldState> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ensure_local(&self) -> Result<()> {
        if is_main_computer(&self.computer_id) {
            Ok(())
        } else {
            bail!(REMOTE_BRIDGE_UNAVAILABLE)
        }
    }

    fn admit(&self, mode: InputMode) -> Result<()> {
        if let Some(ks) = &self.killswitch
            && ks.is_tripped()
        {
            bail!("killswitch_tripped");
        }
        if mode != InputMode::DryRun
            && let Some((store, actor_id)) = &self.latch
        {
            match store.admit(actor_id, None)? {
                LatchAdmit::Paused { .. } => bail!("human_takeover_paused"),
                LatchAdmit::Ended { .. } => bail!("human_takeover_ended"),
                LatchAdmit::Allow | LatchAdmit::Cleared => {}
            }
        }
        if mode == InputMode::Drive && !self.lease.holds(&self.computer_id, &self.session_id) {
            bail!("desktop_drive_lease_not_held");
        }
        self.ensure_local()
    }
}

impl OsBackend for ScopedOsBackend {
    fn os_name(&self) -> &'static str {
        self.guard.os_name()
    }

    fn check_permissions(&self, prompt: bool) -> PermissionState {
        self.guard.check_permissions(prompt)
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        self.guard.displays()
    }

    fn windows(&self, target_app: Option<&str>) -> Result<Vec<WindowInfo>> {
        self.ensure_local()?;
        self.guard.windows(target_app)
    }

    fn capture_tree(&self, target_app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
        self.ensure_local()?;
        self.guard.capture_tree(target_app, max_nodes)
    }

    fn capture_screen(
        &self,
        display_id: Option<u32>,
        exclude_bundle_ids: &[String],
    ) -> Result<RawFrame> {
        self.ensure_local()?;
        self.guard.capture_screen(display_id, exclude_bundle_ids)
    }

    fn execute(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
        target_app: Option<&str>,
    ) -> Result<ExecOutcome> {
        let changes_held = mode != InputMode::DryRun
            && matches!(
                cmd,
                ActionCommand::Hold { .. }
                    | ActionCommand::HoldMouse { .. }
                    | ActionCommand::Release { .. }
                    | ActionCommand::ReleaseMouse
            );
        let mut held = changes_held.then(|| self.held());
        if let Some(held) = held.as_mut()
            && holds_input(held, cmd)
        {
            let out = self.guard.inner.execute(cmd, mode, tree, target_app)?;
            if out.ok {
                held.track(cmd);
            }
            return Ok(out);
        }
        self.admit(mode)?;
        let out = self.guard.execute(cmd, mode, tree, target_app)?;
        if let Some(held) = held.as_mut()
            && !matches!(out.outcome, DispatchOutcome::NotDispatched { .. })
        {
            held.track(cmd);
        }
        Ok(out)
    }

    fn release_all(&self) -> Result<()> {
        let mut held = self.held();
        let button = held.held_mouse();
        let mut failed = Vec::new();
        let mut result = Ok(());
        for release in held.drain_release_commands() {
            let sent = self
                .guard
                .inner
                .execute(&release, InputMode::Background, None, None)
                .and_then(|out| {
                    ensure!(out.ok, "release_refused: {}", out.error.unwrap_or_default());
                    Ok(())
                });
            if sent.is_err() {
                failed.push(release);
                result = result.and(sent);
            }
        }
        retrack(&mut held, failed, button);
        result
    }

    fn window_positions_are_known(&self) -> bool {
        self.guard.window_positions_are_known()
    }

    fn keyboard_focus(&self) -> Result<WindowInfo> {
        self.ensure_local()?;
        self.guard.keyboard_focus()
    }

    fn cursor_point(&self) -> Result<Point> {
        self.ensure_local()?;
        self.guard.cursor_point()
    }

    fn capability_probes(&self) -> Vec<CapabilityProbe> {
        self.guard.capability_probes()
    }

    fn fast_window_probe(&self, target_app: Option<&str>) -> Option<WindowProbe> {
        self.ensure_local().ok()?;
        self.guard.fast_window_probe(target_app)
    }

    fn inspect_point(
        &self,
        point: Point,
        target_app: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        self.ensure_local().ok()?;
        self.guard.inspect_point(point, target_app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{latch::MemoryLatchStore, lease::LeaseKind, policy::SurfaceVerdict};
    use sf_os::MockOsBackend;
    use sf_protocol::{Rect, UiNode};

    struct OwnPolicy;
    impl SurfacePolicy for OwnPolicy {
        fn check_app(&self, app_or_bundle: &str) -> SurfaceVerdict {
            if app_or_bundle.eq_ignore_ascii_case("Constellation")
                || app_or_bundle.starts_with("dev.207studio.harness")
            {
                SurfaceVerdict::deny("own_app", "cannot operate on host app")
            } else {
                SurfaceVerdict::Allow
            }
        }

        fn check_window(&self, window: &WindowInfo) -> SurfaceVerdict {
            if window.is_own {
                SurfaceVerdict::deny("own_window", "cannot operate on host window")
            } else {
                self.check_app(&window.owner_name)
            }
        }

        fn check_url(&self, url: &str) -> SurfaceVerdict {
            if url.contains("127.0.0.1:4207") {
                SurfaceVerdict::deny("own_page", "cannot open host page")
            } else {
                SurfaceVerdict::Allow
            }
        }
    }

    #[derive(Default)]
    struct Desktop {
        mock: MockOsBackend,
        front: Vec<WindowInfo>,
        enumeration_fails: bool,
    }

    impl OsBackend for Desktop {
        fn os_name(&self) -> &'static str {
            self.mock.os_name()
        }
        fn check_permissions(&self, prompt: bool) -> PermissionState {
            self.mock.check_permissions(prompt)
        }
        fn displays(&self) -> Result<Vec<DisplayInfo>> {
            self.mock.displays()
        }
        fn windows(&self, target_app: Option<&str>) -> Result<Vec<WindowInfo>> {
            if self.enumeration_fails {
                bail!("window enumeration failed");
            }
            let mut windows = self.front.clone();
            windows.extend(self.mock.windows(target_app)?);
            Ok(windows)
        }
        fn capture_tree(&self, target_app: Option<&str>, max: usize) -> Result<UiTreeSnapshot> {
            self.mock.capture_tree(target_app, max)
        }
        fn capture_screen(&self, display_id: Option<u32>, ids: &[String]) -> Result<RawFrame> {
            self.mock.capture_screen(display_id, ids)
        }
        fn execute(
            &self,
            cmd: &ActionCommand,
            mode: InputMode,
            tree: Option<&UiTreeSnapshot>,
            target_app: Option<&str>,
        ) -> Result<ExecOutcome> {
            self.mock.execute(cmd, mode, tree, target_app)
        }
        fn release_all(&self) -> Result<()> {
            self.mock.release_all()
        }
        fn window_positions_are_known(&self) -> bool {
            self.mock.window_positions_are_known()
        }
        fn keyboard_focus(&self) -> Result<WindowInfo> {
            self.mock.keyboard_focus()
        }
        fn cursor_point(&self) -> Result<Point> {
            self.mock.cursor_point()
        }
        fn inspect_point(
            &self,
            point: Point,
            target_app: Option<&str>,
        ) -> Option<BTreeMap<String, String>> {
            self.mock.inspect_point(point, target_app)
        }
    }

    fn window(owner: &str, pid: u32, bounds: Rect, is_own: bool) -> WindowInfo {
        WindowInfo {
            pid,
            owner_name: owner.into(),
            title: owner.into(),
            bounds,
            layer: 0,
            is_target: false,
            is_own,
        }
    }

    const SCREEN: Rect = Rect::new(0, 0, 1280, 800);
    const CORNER: Rect = Rect::new(1200, 700, 80, 100);

    fn policed(desktop: Arc<Desktop>) -> PolicyBackend {
        PolicyBackend::new(desktop, Arc::new(OwnPolicy))
    }

    fn click(x: i32, y: i32) -> ActionCommand {
        ActionCommand::Click {
            x,
            y,
            button: MouseButton::Left,
            count: 1,
        }
    }

    fn click_ref(node: &UiNode) -> ActionCommand {
        ActionCommand::ClickRef {
            target_ref: node.ref_id.clone(),
            button: MouseButton::Left,
            count: 1,
        }
    }

    fn started(session: &str) -> DesktopLease {
        let lease = DesktopLease::new();
        lease
            .try_acquire_start("main", session, LeaseKind::UserDelegate)
            .unwrap()
            .commit("r1".into());
        lease
    }

    #[test]
    fn scoped_backend_blocks_own_app_own_url_and_takeover_latch() {
        let desktop = Arc::new(Desktop::default());
        let ks = Arc::new(KillSwitch::new());
        let latch = Arc::new(MemoryLatchStore::new());
        let scoped = ScopedOsBackend::new("s1", "main", desktop.clone(), started("s1"))
            .with_surface_policy(Arc::new(OwnPolicy))
            .with_killswitch(ks.clone())
            .with_latch(latch.clone(), "bot-1");

        assert!(
            scoped
                .capture_tree(Some("dev.207studio.harness"), 100)
                .is_err()
        );
        assert!(
            scoped
                .execute(
                    &click(200, 300),
                    InputMode::Drive,
                    None,
                    Some("Constellation")
                )
                .is_err()
        );
        let own_page = ActionCommand::OpenUrl {
            url: "http://127.0.0.1:4207/v1/cards".into(),
        };
        assert!(
            scoped
                .execute(&own_page, InputMode::Drive, None, None)
                .is_err()
        );
        let run = || scoped.execute(&click(200, 300), InputMode::Drive, None, None);
        assert!(run().unwrap().ok);
        ks.trip(sf_safety::KillReason::Manual);
        assert!(run().is_err());
        ks.reset();
        latch.pause("bot-1", "abc", 10).unwrap();
        assert!(run().is_err());
        latch.clear("bot-1").unwrap();
        assert!(run().unwrap().ok);
        assert_eq!(desktop.mock.executed_actions().len(), 2);
    }

    #[test]
    fn enumeration_failure_refuses_actions_and_capture() {
        let desktop = Arc::new(Desktop {
            enumeration_fails: true,
            ..Desktop::default()
        });
        let guard = policed(desktop.clone());
        assert!(
            guard
                .execute(&click(200, 300), InputMode::Drive, None, None)
                .is_err()
        );
        assert!(guard.capture_screen(None, &[]).is_err());
        assert!(guard.windows(None).is_err());
        assert!(
            guard
                .inspect_point(Point { x: 200, y: 300 }, None)
                .is_none()
        );
        assert!(desktop.mock.executed_actions().is_empty());
    }

    #[test]
    fn overlay_does_not_hide_a_denied_window_below_it() {
        let desktop = Arc::new(Desktop {
            front: vec![
                window("starfall-overlay", 1, SCREEN, false),
                window("Constellation", 2, SCREEN, false),
            ],
            ..Desktop::default()
        });
        let err = policed(desktop.clone())
            .execute(&click(200, 300), InputMode::Drive, None, None)
            .unwrap_err();
        assert!(err.to_string().contains("surface_denied:own_app"));
        assert!(desktop.mock.executed_actions().is_empty());

        let own = Arc::new(Desktop {
            front: vec![window("starfall-overlay", 1, SCREEN, true)],
            ..Desktop::default()
        });
        assert!(
            policed(own)
                .execute(&click(200, 300), InputMode::Drive, None, None)
                .is_err()
        );
    }

    #[test]
    fn semantic_background_reference_does_not_need_the_front_window() {
        let desktop = Arc::new(Desktop {
            front: vec![window("Constellation", 2, SCREEN, false)],
            ..Desktop::default()
        });
        let guard = policed(desktop.clone());
        let tree = desktop.mock.capture_tree(None, 0).unwrap();
        let cmd = click_ref(&tree.nodes[1]);
        assert!(
            guard
                .execute(&cmd, InputMode::Drive, Some(&tree), None)
                .is_err()
        );
        assert!(
            guard
                .execute(&cmd, InputMode::Background, Some(&tree), None)
                .unwrap()
                .ok
        );
        assert!(
            guard
                .execute(&cmd, InputMode::Background, None, None)
                .is_err()
        );
    }

    #[test]
    fn keyboard_and_cursor_actions_check_the_live_destination() {
        let desktop = Arc::new(Desktop::default());
        let guard = policed(desktop.clone());
        desktop
            .mock
            .set_keyboard_focus(Some(window("Constellation", 2, SCREEN, false)));
        let key = || "shift".to_owned();
        for cmd in [
            ActionCommand::Type { text: "x".into() },
            ActionCommand::Paste { text: "x".into() },
            ActionCommand::Press { keys: vec![key()] },
            ActionCommand::Hold { key: key() },
        ] {
            for mode in [InputMode::Drive, InputMode::Background] {
                assert!(guard.execute(&cmd, mode, None, None).is_err(), "{cmd:?}");
            }
        }
        assert!(desktop.mock.executed_actions().is_empty());

        let covered = Arc::new(Desktop {
            front: vec![window("Constellation", 2, SCREEN, false)],
            ..Desktop::default()
        });
        let hold = ActionCommand::HoldMouse {
            button: MouseButton::Left,
        };
        assert!(
            policed(covered.clone())
                .execute(&hold, InputMode::Drive, None, None)
                .is_err()
        );
        assert!(covered.mock.executed_actions().is_empty());
    }

    #[test]
    fn unknown_window_positions_black_out_and_refuse_coordinates() {
        let secure_only = Arc::new(Desktop::default());
        secure_only.mock.set_window_positions_known(false);
        let tree = secure_only.mock.capture_tree(None, 0).unwrap();
        let frame = policed(secure_only)
            .capture(None, &[], Some(&tree))
            .unwrap();
        assert!(frame.bgra.iter().all(|b| *b == 0));

        let denied = Arc::new(Desktop {
            front: vec![window("Constellation", 2, CORNER, false)],
            ..Desktop::default()
        });
        denied.mock.set_window_positions_known(false);
        let guard = policed(denied.clone());
        let frame = guard.capture_screen(None, &[]).unwrap();
        assert!(frame.bgra.iter().all(|b| *b == 0));
        assert!(
            guard
                .execute(&click(200, 300), InputMode::Drive, None, None)
                .is_err()
        );
        assert!(denied.mock.executed_actions().is_empty());
        assert!(
            guard
                .execute(
                    &click_ref(&tree.nodes[1]),
                    InputMode::Background,
                    Some(&tree),
                    None
                )
                .unwrap()
                .ok
        );
    }

    #[test]
    fn a_session_can_always_release_only_its_own_held_inputs() {
        let desktop = Arc::new(Desktop::default());
        let ks = Arc::new(KillSwitch::new());
        let latch = Arc::new(MemoryLatchStore::new());
        let scoped = |session: &str| {
            ScopedOsBackend::new(session, "main", desktop.clone(), DesktopLease::new())
                .with_killswitch(ks.clone())
                .with_latch(latch.clone(), "bot-1")
        };
        let (mine, other) = (scoped("s1"), scoped("s2"));
        let hold = |backend: &ScopedOsBackend, key: &str| {
            let cmd = ActionCommand::Hold { key: key.into() };
            assert!(
                backend
                    .execute(&cmd, InputMode::Background, None, None)
                    .unwrap()
                    .ok
            );
        };
        let release = |key: &str| {
            mine.execute(
                &ActionCommand::Release { key: key.into() },
                InputMode::Drive,
                None,
                None,
            )
        };
        hold(&other, "alt");
        hold(&mine, "shift");
        hold(&mine, "ctrl");
        hold(&mine, "meta");
        ks.trip(sf_safety::KillReason::Manual);
        latch.pause("bot-1", "abc", 10).unwrap();

        assert!(release("shift").unwrap().ok);
        assert!(release("alt").is_err());
        assert!(release("shift").is_err());
        assert_eq!(desktop.mock.held_inputs().0, ["alt", "ctrl", "meta"]);
        mine.release_all().unwrap();
        assert_eq!(desktop.mock.held_inputs().0, ["alt"]);
    }
}
