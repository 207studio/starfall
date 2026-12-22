use super::*;
use sf_protocol::{
    ActionCommand, DisplayInfo, InputMode, PermissionState, Point, UiTreeSnapshot,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const NEEDS_FRONT_CODE: &str = "needs_front";
pub const AX_ENHANCED_ATTR: &str = "AXEnhancedUserInterface";
pub const AX_MANUAL_ATTR: &str = "AXManualAccessibility";

pub trait AxFlagTarget {
    fn flag(&self, attr: &str) -> Option<bool>;
    fn set_flag(&self, attr: &str, value: bool) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxEnhanceStatus {
    NotNeeded,
    VoiceOverActive,
    AlreadyOn,
    Refused,
    SetAndPendingRestore,
    Restored,
}

pub struct AxEnhanceGuard<'a, T: AxFlagTarget> {
    target: &'a T,
    status: AxEnhanceStatus,
    manual_enabled: bool,
    restored_ok: Option<bool>,
}

impl<'a, T: AxFlagTarget> AxEnhanceGuard<'a, T> {
    pub fn acquire(target: &'a T, enable_manual: bool, voiceover: bool) -> Self {
        let manual_enabled = enable_manual && target.set_flag(AX_MANUAL_ATTR, true);
        let status = if voiceover {
            AxEnhanceStatus::VoiceOverActive
        } else if target.flag(AX_ENHANCED_ATTR) == Some(true) {
            AxEnhanceStatus::AlreadyOn
        } else if target.set_flag(AX_ENHANCED_ATTR, true) {
            AxEnhanceStatus::SetAndPendingRestore
        } else {
            AxEnhanceStatus::Refused
        };
        Self {
            target,
            status,
            manual_enabled,
            restored_ok: None,
        }
    }

    pub fn status(&self) -> AxEnhanceStatus {
        self.status
    }

    pub fn enabled_now(&self) -> bool {
        self.manual_enabled || self.status == AxEnhanceStatus::SetAndPendingRestore
    }

    pub fn restored_ok(&self) -> Option<bool> {
        self.restored_ok
    }

    pub fn put_back(&mut self) {
        if self.status == AxEnhanceStatus::SetAndPendingRestore {
            self.restored_ok = Some(self.target.set_flag(AX_ENHANCED_ATTR, false));
            self.status = AxEnhanceStatus::Restored;
        }
    }
}

impl<T: AxFlagTarget> Drop for AxEnhanceGuard<'_, T> {
    fn drop(&mut self) {
        self.put_back();
    }
}

pub fn behind_refusal_for(cmd: &ActionCommand, mode: InputMode) -> Option<&'static str> {
    if mode == InputMode::Drive {
        return Some("drive mode");
    }
    if mode == InputMode::DryRun {
        return None;
    }
    match cmd {
        ActionCommand::FocusApp { .. } => Some("focusing an app"),
        ActionCommand::Click { .. } | ActionCommand::DoubleClick { .. } => Some("a coordinate click"),
        ActionCommand::Move { .. } => Some("pointer movement"),
        ActionCommand::Drag { .. } => Some("a drag"),
        ActionCommand::Scroll { .. } => Some("a scroll"),
        ActionCommand::Hold { .. }
        | ActionCommand::Release { .. }
        | ActionCommand::HoldMouse { .. }
        | ActionCommand::ReleaseMouse => Some("holding input"),
        ActionCommand::Paste { .. } | ActionCommand::PasteRef { .. } | ActionCommand::PasteTarget { .. } => {
            Some("clipboard paste")
        }
        ActionCommand::Type { .. } | ActionCommand::Press { .. } => Some("untargeted keyboard input"),
        _ => None,
    }
}

pub struct BehindBackend {
    inner: Arc<dyn OsBackend>,
}

impl BehindBackend {
    pub fn new(inner: Arc<dyn OsBackend>) -> Self {
        Self { inner }
    }
}

impl OsBackend for BehindBackend {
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
        self.inner.windows(target_app)
    }

    fn capture_tree(&self, target_app: Option<&str>, max_nodes: usize) -> Result<UiTreeSnapshot> {
        self.inner.capture_tree(target_app, max_nodes)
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
        if let Some(what) = behind_refusal_for(cmd, mode) {
            return Ok(ExecOutcome::needs_front(what));
        }
        let safe_mode = if mode == InputMode::DryRun {
            InputMode::DryRun
        } else {
            InputMode::Background
        };
        self.inner.execute(cmd, safe_mode, tree, target_app)
    }

    fn release_all(&self) -> Result<()> {
        Ok(())
    }

    fn capability_probes(&self) -> Vec<CapabilityProbe> {
        self.inner.capability_probes()
    }

    fn fast_window_probe(&self, target_app: Option<&str>) -> Option<WindowProbe> {
        self.inner.fast_window_probe(target_app)
    }

    fn inspect_point(
        &self,
        point: Point,
        target_app: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        self.inner.inspect_point(point, target_app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeAx {
        enhanced: RefCell<Option<bool>>,
        refuse_set: bool,
        writes: RefCell<Vec<(String, bool)>>,
    }

    impl FakeAx {
        fn new(initial: Option<bool>, refuse_set: bool) -> Self {
            Self {
                enhanced: RefCell::new(initial),
                refuse_set,
                writes: RefCell::new(Vec::new()),
            }
        }
    }

    impl AxFlagTarget for FakeAx {
        fn flag(&self, attr: &str) -> Option<bool> {
            (attr == AX_ENHANCED_ATTR).then(|| *self.enhanced.borrow()).flatten()
        }

        fn set_flag(&self, attr: &str, value: bool) -> bool {
            if self.refuse_set && attr == AX_ENHANCED_ATTR {
                return false;
            }
            self.writes.borrow_mut().push((attr.to_owned(), value));
            if attr == AX_ENHANCED_ATTR {
                *self.enhanced.borrow_mut() = Some(value);
            }
            true
        }
    }

    #[test]
    fn ax_enhance_guard_protects_voiceover_and_restores_only_what_it_turned_on() {
        let vo_target = FakeAx::new(Some(false), false);
        {
            let guard = AxEnhanceGuard::acquire(&vo_target, true, true);
            assert_eq!(guard.status(), AxEnhanceStatus::VoiceOverActive);
        }
        assert_eq!(*vo_target.enhanced.borrow(), Some(false));
        assert!(
            !vo_target
                .writes
                .borrow()
                .iter()
                .any(|(k, _)| k == AX_ENHANCED_ATTR)
        );

        let already_on = FakeAx::new(Some(true), false);
        {
            let guard = AxEnhanceGuard::acquire(&already_on, false, false);
            assert_eq!(guard.status(), AxEnhanceStatus::AlreadyOn);
        }
        assert_eq!(*already_on.enhanced.borrow(), Some(true));
        assert!(already_on.writes.borrow().is_empty());

        let was_off = FakeAx::new(Some(false), false);
        {
            let guard = AxEnhanceGuard::acquire(&was_off, true, false);
            assert_eq!(guard.status(), AxEnhanceStatus::SetAndPendingRestore);
            assert_eq!(*was_off.enhanced.borrow(), Some(true));
        }
        assert_eq!(*was_off.enhanced.borrow(), Some(false));
        assert_eq!(
            was_off.writes.borrow().as_slice(),
            &[
                (AX_MANUAL_ATTR.to_owned(), true),
                (AX_ENHANCED_ATTR.to_owned(), true),
                (AX_ENHANCED_ATTR.to_owned(), false),
            ]
        );
    }

    #[test]
    fn behind_backend_refuses_foreground_actions_with_needs_front_and_never_escalates() {
        let mock = Arc::new(MockOsBackend::new());
        let behind = BehindBackend::new(mock.clone());
        let tree = behind.capture_tree(None, 0).unwrap();

        for cmd in [
            ActionCommand::FocusApp {
                app: "Directory".into(),
            },
            ActionCommand::Click {
                x: 100,
                y: 100,
                button: MouseButton::Left,
                count: 1,
            },
            ActionCommand::Scroll {
                x: 100,
                y: 100,
                dx: 0,
                dy: 10,
            },
            ActionCommand::Paste {
                text: "hello".into(),
            },
        ] {
            let out = behind
                .execute(&cmd, InputMode::Background, Some(&tree), None)
                .unwrap();
            assert!(!out.ok);
            assert_eq!(out.via, NEEDS_FRONT_CODE);
            assert!(out.error.as_deref().is_some_and(|e| e.contains(NEEDS_FRONT_CODE)));
        }

        let drive_refused = behind
            .execute(
                &ActionCommand::ClickRef {
                    target_ref: "@e2".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                InputMode::Drive,
                Some(&tree),
                None,
            )
            .unwrap();
        assert!(!drive_refused.ok);
        assert_eq!(drive_refused.via, NEEDS_FRONT_CODE);
        assert!(mock.executed_actions().is_empty());

        let bg_ok = behind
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
        assert!(bg_ok.ok);
        assert_eq!(mock.executed_actions().len(), 1);
    }
}
