use crate::{
    frame::mask_rects,
    latch::{LatchAdmit, LatchStore},
    lease::{DesktopLease, is_main_computer},
    policy::{AllowAllSurfacePolicy, SurfacePolicy, SurfaceVerdict},
};
use anyhow::{Result, bail};
use sf_os::{CapabilityProbe, ExecOutcome, OsBackend, RawFrame, WindowInfo, WindowProbe};
use sf_protocol::{
    ActionCommand, DisplayInfo, InputMode, PermissionState, Point, Rect, UiTreeSnapshot, new_id,
};
use sf_safety::{KillReason, KillSwitch};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

const REMOTE_BRIDGE_UNAVAILABLE: &str = "remote_computer_bridge_unavailable";
const POINTER_TAKEOVER_SQ_PX: f64 = 36.0;

pub fn pointer_taken_over(left_at: Option<(f64, f64)>, now: (f64, f64), escape: bool) -> bool {
    if escape {
        return true;
    }
    let Some((lx, ly)) = left_at else {
        return false;
    };
    let dx = now.0 - lx;
    let dy = now.1 - ly;
    dx * dx + dy * dy > POINTER_TAKEOVER_SQ_PX
}

pub struct TakeoverMonitor {
    killswitch: Arc<KillSwitch>,
    latch: Option<(Arc<dyn LatchStore>, String)>,
    left_at: Mutex<Option<(f64, f64)>>,
}

impl TakeoverMonitor {
    pub fn new(killswitch: Arc<KillSwitch>) -> Self {
        Self {
            killswitch,
            latch: None,
            left_at: Mutex::new(None),
        }
    }

    pub fn with_latch(mut self, store: Arc<dyn LatchStore>, actor_id: impl Into<String>) -> Self {
        self.latch = Some((store, actor_id.into()));
        self
    }

    pub fn note_cursor(&self, pos: (f64, f64)) {
        *self.left_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(pos);
    }

    pub fn clear_cursor(&self) {
        *self.left_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn poll_takeover(
        &self,
        mode: InputMode,
        cursor: (f64, f64),
        escape: bool,
        now_ms: i64,
    ) -> bool {
        let left_at = *self.left_at.lock().unwrap_or_else(|e| e.into_inner());
        if !pointer_taken_over(left_at, cursor, escape) {
            return false;
        }
        let tripped = if escape {
            self.killswitch.record_escape(now_ms);
            if mode == InputMode::Drive {
                self.killswitch.trip(KillReason::HumanInput);
                true
            } else {
                self.killswitch.is_tripped()
            }
        } else {
            self.killswitch.record_human_input(mode)
        };
        if tripped
            && let Some((store, actor_id)) = &self.latch
        {
            let latch_id = new_id();
            let _ = store.pause(actor_id, &latch_id, now_ms);
        }
        tripped
    }
}

pub struct ScopedOsBackend {
    session_id: String,
    computer_id: String,
    inner: Arc<dyn OsBackend>,
    lease: DesktopLease,
    surface_policy: Arc<dyn SurfacePolicy>,
    killswitch: Option<Arc<KillSwitch>>,
    latch: Option<(Arc<dyn LatchStore>, String)>,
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
            inner,
            lease,
            surface_policy: Arc::new(AllowAllSurfacePolicy),
            killswitch: None,
            latch: None,
        }
    }

    pub fn with_surface_policy(mut self, policy: Arc<dyn SurfacePolicy>) -> Self {
        self.surface_policy = policy;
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

    fn holds_lease(&self) -> bool {
        self.lease.holds(&self.computer_id, &self.session_id)
    }

    fn ensure_local(&self) -> Result<()> {
        if is_main_computer(&self.computer_id) {
            Ok(())
        } else {
            bail!(REMOTE_BRIDGE_UNAVAILABLE)
        }
    }

    fn check_app_allowed(&self, app: &str) -> Result<()> {
        match self.surface_policy.check_app(app) {
            SurfaceVerdict::Allow => Ok(()),
            SurfaceVerdict::Deny { code, reason } => bail!("surface_denied:{code}: {reason}"),
        }
    }

    fn check_url_allowed(&self, url: &str) -> Result<()> {
        match self.surface_policy.check_url(url) {
            SurfaceVerdict::Allow => Ok(()),
            SurfaceVerdict::Deny { code, reason } => bail!("surface_denied:{code}: {reason}"),
        }
    }

    fn point_on_denied_window(&self, pt: Point) -> Option<String> {
        let windows = self.inner.windows(None).ok()?;
        for win in windows {
            if win.bounds.contains(pt) {
                return match self.surface_policy.check_window(&win) {
                    SurfaceVerdict::Allow => None,
                    SurfaceVerdict::Deny { code, reason } => {
                        Some(format!("surface_denied:{code}: {reason}"))
                    }
                };
            }
        }
        None
    }

    fn action_points(cmd: &ActionCommand, tree: Option<&UiTreeSnapshot>) -> Vec<Point> {
        if let Some(ref_id) = cmd.target_ref()
            && let Some(node) = tree.and_then(|t| t.nodes.iter().find(|n| n.ref_id == ref_id))
        {
            return vec![node.bounds.center()];
        }
        match *cmd {
            ActionCommand::Click { x, y, .. }
            | ActionCommand::DoubleClick { x, y }
            | ActionCommand::Move { x, y }
            | ActionCommand::Scroll { x, y, .. } => vec![Point { x, y }],
            ActionCommand::Drag { x1, y1, x2, y2 } => {
                vec![Point { x: x1, y: y1 }, Point { x: x2, y: y2 }]
            }
            ActionCommand::Inspect { rect } => vec![rect.center()],
            _ => Vec::new(),
        }
    }
}

impl OsBackend for ScopedOsBackend {
    fn os_name(&self) -> &'static str {
        self.inner.os_name()
    }

    fn check_permissions(&self, prompt: bool) -> PermissionState {
        self.inner.check_permissions(prompt)
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        self.inner.displays()
    }

    fn windows(&self, target_app: Option<&str>) -> Result<Vec<WindowInfo>> {
        self.ensure_local()?;
        if let Some(app) = target_app {
            self.check_app_allowed(app)?;
        }
        let all = self.inner.windows(target_app)?;
        Ok(all
            .into_iter()
            .filter(|w| self.surface_policy.check_window(w).is_allowed())
            .collect())
    }

    fn capture_tree(
        &self,
        target_app: Option<&str>,
        max_nodes: usize,
    ) -> Result<UiTreeSnapshot> {
        self.ensure_local()?;
        if let Some(app) = target_app {
            self.check_app_allowed(app)?;
        }
        let tree = self.inner.capture_tree(target_app, max_nodes)?;
        self.check_app_allowed(&tree.app_name)?;
        Ok(tree)
    }

    fn capture_screen(
        &self,
        display_id: Option<u32>,
        exclude_bundle_ids: &[String],
    ) -> Result<RawFrame> {
        self.ensure_local()?;
        let mut merged = self.surface_policy.excluded_bundle_ids();
        for id in exclude_bundle_ids {
            if !merged.iter().any(|e| e.eq_ignore_ascii_case(id)) {
                merged.push(id.clone());
            }
        }
        let mut frame = self.inner.capture_screen(display_id, &merged)?;
        if let Ok(windows) = self.inner.windows(None) {
            let denied: Vec<Rect> = windows
                .iter()
                .filter(|w| !self.surface_policy.check_window(w).is_allowed())
                .map(|w| w.bounds)
                .collect();
            if !denied.is_empty() {
                mask_rects(&mut frame, &denied)?;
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
        if mode == InputMode::Drive && !self.holds_lease() {
            bail!("desktop_drive_lease_not_held");
        }
        self.ensure_local()?;
        if let Some(app) = target_app {
            self.check_app_allowed(app)?;
        }
        if let Some(t) = tree {
            self.check_app_allowed(&t.app_name)?;
        }
        match cmd {
            ActionCommand::OpenApp { app } | ActionCommand::FocusApp { app } => {
                self.check_app_allowed(app)?;
            }
            ActionCommand::OpenUrl { url } => {
                self.check_url_allowed(url)?;
            }
            _ => {}
        }
        if mode != InputMode::DryRun {
            for pt in Self::action_points(cmd, tree) {
                if let Some(err) = self.point_on_denied_window(pt) {
                    bail!("{err}");
                }
            }
        }
        self.inner.execute(cmd, mode, tree, target_app)
    }

    fn release_all(&self) -> Result<()> {
        if is_main_computer(&self.computer_id) && self.holds_lease() {
            self.inner.release_all()
        } else {
            Ok(())
        }
    }

    fn capability_probes(&self) -> Vec<CapabilityProbe> {
        self.inner.capability_probes()
    }

    fn fast_window_probe(&self, target_app: Option<&str>) -> Option<WindowProbe> {
        self.ensure_local().ok()?;
        if let Some(app) = target_app
            && !self.surface_policy.check_app(app).is_allowed()
        {
            return None;
        }
        self.inner.fast_window_probe(target_app)
    }

    fn inspect_point(
        &self,
        point: Point,
        target_app: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        self.ensure_local().ok()?;
        if let Some(app) = target_app
            && !self.surface_policy.check_app(app).is_allowed()
        {
            return None;
        }
        if self.point_on_denied_window(point).is_some() {
            return None;
        }
        self.inner.inspect_point(point, target_app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{latch::MemoryLatchStore, lease::LeaseKind};
    use sf_os::MockOsBackend;
    use sf_protocol::MouseButton;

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

        fn check_url(&self, url: &str) -> SurfaceVerdict {
            if url.contains("127.0.0.1:4207") || url.contains("constellation.207studio.dev") {
                SurfaceVerdict::deny("own_page", "cannot open host page")
            } else {
                SurfaceVerdict::Allow
            }
        }
    }

    struct RenamedMock {
        app_name: String,
        inner: MockOsBackend,
    }

    impl OsBackend for RenamedMock {
        fn os_name(&self) -> &'static str {
            self.inner.os_name()
        }
        fn check_permissions(&self, prompt: bool) -> PermissionState {
            self.inner.check_permissions(prompt)
        }
        fn displays(&self) -> Result<Vec<DisplayInfo>> {
            self.inner.displays()
        }
        fn windows(&self, target_app: Option<&str>) -> Result<Vec<WindowInfo>> {
            let mut list = self.inner.windows(target_app)?;
            for w in &mut list {
                w.owner_name = self.app_name.clone();
            }
            Ok(list)
        }
        fn capture_tree(&self, target_app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
            let mut t = self.inner.capture_tree(target_app, max_nodes)?;
            t.app_name = self.app_name.clone();
            Ok(t)
        }
        fn capture_screen(
            &self,
            display_id: Option<u32>,
            exclude_bundle_ids: &[String],
        ) -> Result<RawFrame> {
            self.inner.capture_screen(display_id, exclude_bundle_ids)
        }
        fn execute(
            &self,
            cmd: &ActionCommand,
            mode: InputMode,
            tree: Option<&UiTreeSnapshot>,
            target_app: Option<&str>,
        ) -> Result<ExecOutcome> {
            self.inner.execute(cmd, mode, tree, target_app)
        }
        fn release_all(&self) -> Result<()> {
            self.inner.release_all()
        }
    }

    fn sample_mock(app_name: &str) -> Arc<dyn OsBackend> {
        Arc::new(RenamedMock {
            app_name: app_name.into(),
            inner: MockOsBackend::new(),
        })
    }

    #[test]
    fn scoped_backend_blocks_own_app_own_url_and_takeover_latch() {
        let lease = DesktopLease::new();
        let mut start = lease
            .try_acquire_start("main", "s1", LeaseKind::UserDelegate)
            .unwrap();
        start.commit("r1".into());
        let ks = Arc::new(KillSwitch::new());
        let latch = Arc::new(MemoryLatchStore::new());

        let own = ScopedOsBackend::new("s1", "main", sample_mock("Constellation"), lease.clone())
            .with_surface_policy(Arc::new(OwnPolicy));
        assert!(own.capture_tree(None, 100).is_err());
        assert!(own.capture_tree(Some("dev.207studio.harness"), 100).is_err());
        assert!(
            own.execute(
                &ActionCommand::Click {
                    x: 40,
                    y: 30,
                    button: MouseButton::Left,
                    count: 1,
                },
                InputMode::Drive,
                None,
                Some("Constellation"),
            )
            .is_err()
        );
        assert!(
            own.execute(
                &ActionCommand::OpenUrl {
                    url: "http://127.0.0.1:4207/v1/cards".into(),
                },
                InputMode::Drive,
                None,
                None,
            )
            .is_err()
        );

        let calc = ScopedOsBackend::new("s1", "main", sample_mock("Calculator"), lease)
            .with_surface_policy(Arc::new(OwnPolicy))
            .with_killswitch(ks.clone())
            .with_latch(latch.clone(), "bot-1");
        assert!(calc.capture_tree(None, 100).is_ok());

        let monitor = TakeoverMonitor::new(ks.clone()).with_latch(latch.clone(), "bot-1");
        monitor.note_cursor((100.0, 100.0));
        assert!(!monitor.poll_takeover(InputMode::Drive, (103.0, 103.0), false, 10));
        assert!(monitor.poll_takeover(InputMode::Drive, (110.0, 100.0), false, 20));
        assert!(ks.is_tripped());
        assert!(matches!(
            latch.admit("bot-1", Some(i64::MAX)).unwrap(),
            LatchAdmit::Paused { .. }
        ));
        assert!(
            calc.execute(
                &ActionCommand::Click {
                    x: 40,
                    y: 30,
                    button: MouseButton::Left,
                    count: 1,
                },
                InputMode::Drive,
                None,
                None,
            )
            .is_err()
        );
        ks.reset();
        assert!(
            calc.execute(
                &ActionCommand::Click {
                    x: 40,
                    y: 30,
                    button: MouseButton::Left,
                    count: 1,
                },
                InputMode::Drive,
                None,
                None,
            )
            .is_err(),
            "persistent pause latch still blocks after killswitch reset until hand-back"
        );
        latch.clear("bot-1").unwrap();
        assert!(
            calc.execute(
                &ActionCommand::Click {
                    x: 40,
                    y: 30,
                    button: MouseButton::Left,
                    count: 1,
                },
                InputMode::Drive,
                None,
                None,
            )
            .is_ok()
        );
    }
}
