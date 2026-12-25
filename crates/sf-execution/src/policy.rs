use crate::frame::{FrameAudience, mask_rects, secure_rects};
use anyhow::{Context, Result, bail};
use sf_os::{
    CapabilityProbe, ExecOutcome, OsBackend, RawFrame, WindowInfo, WindowProbe,
    is_non_occluding_overlay,
};
use sf_protocol::{
    ActionCommand, DisplayInfo, InputMode, PermissionState, Point, Rect, UiTreeSnapshot,
};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SurfaceVerdict {
    Allow,
    Deny { code: String, reason: String },
}

impl SurfaceVerdict {
    pub fn deny(code: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Deny {
            code: code.into(),
            reason: reason.into(),
        }
    }

    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

pub trait SurfacePolicy: Send + Sync {
    fn check_app(&self, app_or_bundle: &str) -> SurfaceVerdict;

    fn check_window(&self, window: &WindowInfo) -> SurfaceVerdict {
        self.check_app(&window.owner_name)
    }

    fn check_url(&self, url: &str) -> SurfaceVerdict;

    fn excluded_bundle_ids(&self) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AllowAllSurfacePolicy;

impl SurfacePolicy for AllowAllSurfacePolicy {
    fn check_app(&self, _app_or_bundle: &str) -> SurfaceVerdict {
        SurfaceVerdict::Allow
    }

    fn check_url(&self, _url: &str) -> SurfaceVerdict {
        SurfaceVerdict::Allow
    }
}

enum Destination {
    Points(Vec<Point>),
    FocusedWindow,
    Cursor,
    None,
}

impl Destination {
    fn of(cmd: &ActionCommand, tree: Option<&UiTreeSnapshot>) -> Result<Self> {
        use ActionCommand::*;
        Ok(match cmd {
            ClickRef { target_ref, .. }
            | TypeRef { target_ref, .. }
            | PasteRef { target_ref, .. }
            | FocusRef { target_ref } => {
                let node = tree
                    .and_then(|t| t.nodes.iter().find(|n| n.ref_id == *target_ref))
                    .context("unresolved_destination: unknown UI reference")?;
                Self::Points(vec![node.bounds.center()])
            }
            &(Click { x, y, .. } | DoubleClick { x, y } | Move { x, y } | Scroll { x, y, .. }) => {
                Self::Points(vec![Point { x, y }])
            }
            &Drag { x1, y1, x2, y2 } => {
                Self::Points(vec![Point { x: x1, y: y1 }, Point { x: x2, y: y2 }])
            }
            Inspect { rect } => Self::Points(vec![rect.center()]),
            Type { .. } | Paste { .. } | Press { .. } | Hold { .. } => Self::FocusedWindow,
            HoldMouse { .. } => Self::Cursor,
            ClickTarget { .. } | TypeTarget { .. } | PasteTarget { .. } | FocusTarget { .. } => {
                bail!("unresolved_destination: target name is not bound to a reference")
            }
            Release { .. }
            | ReleaseMouse
            | Wait { .. }
            | Say { .. }
            | Note { .. }
            | OpenApp { .. }
            | FocusApp { .. }
            | OpenUrl { .. }
            | Shell { .. }
            | FillSecret { .. }
            | Screenshot
            | AskUser { .. }
            | Fail { .. }
            | Done { .. } => Self::None,
        })
    }
}

fn enforce(verdict: SurfaceVerdict) -> Result<()> {
    match verdict {
        SurfaceVerdict::Allow => Ok(()),
        SurfaceVerdict::Deny { code, reason } => bail!("surface_denied:{code}: {reason}"),
    }
}

#[derive(Clone)]
pub struct PolicyBackend {
    pub(crate) inner: Arc<dyn OsBackend>,
    pub(crate) policy: Arc<dyn SurfacePolicy>,
}

impl PolicyBackend {
    pub fn new(inner: Arc<dyn OsBackend>, policy: Arc<dyn SurfacePolicy>) -> Self {
        Self { inner, policy }
    }

    pub fn capture(
        &self,
        display_id: Option<u32>,
        extra_exclude_bundle_ids: &[String],
        tree: Option<&UiTreeSnapshot>,
    ) -> Result<RawFrame> {
        self.capture_for(
            FrameAudience::Agent,
            display_id,
            extra_exclude_bundle_ids,
            tree,
        )
    }

    pub(crate) fn capture_for(
        &self,
        audience: FrameAudience,
        display_id: Option<u32>,
        extra_exclude_bundle_ids: &[String],
        tree: Option<&UiTreeSnapshot>,
    ) -> Result<RawFrame> {
        let mut excluded = self.policy.excluded_bundle_ids();
        for id in extra_exclude_bundle_ids {
            if !excluded.iter().any(|e| e.eq_ignore_ascii_case(id)) {
                excluded.push(id.clone());
            }
        }
        let mut frame = self.inner.capture_screen(display_id, &excluded)?;
        let mut hidden: Vec<Rect> = tree.into_iter().flat_map(secure_rects).collect();
        if audience == FrameAudience::Agent {
            hidden.extend(
                self.inner
                    .windows(None)?
                    .iter()
                    .filter(|w| !self.policy.check_window(w).is_allowed())
                    .map(|w| w.bounds),
            );
        }
        if !hidden.is_empty() {
            if self.inner.window_positions_are_known() {
                mask_rects(&mut frame, &hidden)?;
            } else {
                frame.bgra.fill(0);
            }
        }
        Ok(frame)
    }

    fn check_app(&self, app: &str) -> Result<()> {
        enforce(self.policy.check_app(app))
    }

    fn check_window(&self, window: &WindowInfo) -> Result<()> {
        enforce(self.policy.check_window(window))
    }

    fn check_points(&self, points: &[Point], owner: Option<u32>) -> Result<()> {
        let mut windows = self.inner.windows(None)?;
        windows.retain(|w| owner.is_none_or(|pid| w.pid == pid));
        if !self.inner.window_positions_are_known() {
            return windows.iter().try_for_each(|w| self.check_window(w));
        }
        for &point in points {
            for window in windows.iter().filter(|w| w.bounds.contains(point)) {
                self.check_window(window)?;
                if !is_non_occluding_overlay(window) {
                    break;
                }
            }
        }
        Ok(())
    }

    fn check_destination(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
    ) -> Result<()> {
        match Destination::of(cmd, tree)? {
            Destination::Points(points) => {
                let behind = mode == InputMode::Background && cmd.target_ref().is_some();
                self.check_points(&points, tree.filter(|_| behind).map(|t| t.app_pid))
            }
            Destination::FocusedWindow => self.check_window(&self.inner.keyboard_focus()?),
            Destination::Cursor => self.check_points(&[self.inner.cursor_point()?], None),
            Destination::None => Ok(()),
        }
    }
}

impl OsBackend for PolicyBackend {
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
        if let Some(app) = target_app {
            self.check_app(app)?;
        }
        let mut windows = self.inner.windows(target_app)?;
        windows.retain(|w| self.policy.check_window(w).is_allowed());
        Ok(windows)
    }

    fn capture_tree(&self, target_app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
        if let Some(app) = target_app {
            self.check_app(app)?;
        }
        let tree = self.inner.capture_tree(target_app, max_nodes)?;
        self.check_app(&tree.app_name)?;
        Ok(tree)
    }

    fn capture_screen(
        &self,
        display_id: Option<u32>,
        exclude_bundle_ids: &[String],
    ) -> Result<RawFrame> {
        self.capture(display_id, exclude_bundle_ids, None)
    }

    fn execute(
        &self,
        cmd: &ActionCommand,
        mode: InputMode,
        tree: Option<&UiTreeSnapshot>,
        target_app: Option<&str>,
    ) -> Result<ExecOutcome> {
        if let Some(app) = target_app {
            self.check_app(app)?;
        }
        if let Some(t) = tree {
            self.check_app(&t.app_name)?;
        }
        match cmd {
            ActionCommand::OpenApp { app } | ActionCommand::FocusApp { app } => {
                self.check_app(app)?;
            }
            ActionCommand::OpenUrl { url } => enforce(self.policy.check_url(url))?,
            _ => {}
        }
        if mode != InputMode::DryRun {
            self.check_destination(cmd, mode, tree)?;
        }
        self.inner.execute(cmd, mode, tree, target_app)
    }

    fn release_all(&self) -> Result<()> {
        self.inner.release_all()
    }

    fn window_positions_are_known(&self) -> bool {
        self.inner.window_positions_are_known()
    }

    fn keyboard_focus(&self) -> Result<WindowInfo> {
        let window = self.inner.keyboard_focus()?;
        self.check_window(&window)?;
        Ok(window)
    }

    fn cursor_point(&self) -> Result<Point> {
        self.inner.cursor_point()
    }

    fn capability_probes(&self) -> Vec<CapabilityProbe> {
        self.inner.capability_probes()
    }

    fn fast_window_probe(&self, target_app: Option<&str>) -> Option<WindowProbe> {
        if let Some(app) = target_app {
            self.check_app(app).ok()?;
        }
        self.inner.fast_window_probe(target_app)
    }

    fn inspect_point(
        &self,
        point: Point,
        target_app: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        if let Some(app) = target_app {
            self.check_app(app).ok()?;
        }
        self.check_points(&[point], None).ok()?;
        self.inner.inspect_point(point, target_app)
    }
}
