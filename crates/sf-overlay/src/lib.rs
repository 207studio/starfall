use serde::{Deserialize, Serialize};
use sf_protocol::{Point, Rect};
use std::sync::Arc;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod stub;

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(target_os = "macos"))]
use stub as platform;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum OverlayPhase {
    Observing = 0,
    Thinking = 1,
    Acting = 2,
    SkillReplay = 3,
    Confirming = 4,
    Done = 5,
    Error = 6,
}

impl OverlayPhase {
    pub const fn code(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlayCommand {
    Show {
        display: Rect,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<Rect>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Rect>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<Point>,
        #[serde(default)]
        click_ripple: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gaze: Option<Point>,
        phase: OverlayPhase,
        label: String,
        #[serde(default)]
        elapsed_ms: u64,
    },
    Hide,
    Quit,
}

#[derive(Clone, Debug, Default)]
pub struct OverlayHandle {
    inner: Option<Arc<platform::PlatformOverlay>>,
}

impl OverlayHandle {
    pub fn spawn() -> Self {
        if overlay_disabled() {
            return Self::noop();
        }
        Self {
            inner: platform::PlatformOverlay::spawn(),
        }
    }

    pub fn noop() -> Self {
        Self { inner: None }
    }

    pub fn is_active(&self) -> bool {
        self.inner.as_deref().is_some_and(platform::PlatformOverlay::is_active)
    }

    pub fn send(&self, cmd: &OverlayCommand) {
        if let Some(inner) = self.inner.as_deref() {
            inner.send(cmd);
        }
    }

    pub fn show(
        &self,
        display: Rect,
        window: Option<Rect>,
        target: Option<Rect>,
        phase: OverlayPhase,
        label: impl Into<String>,
        elapsed_ms: u64,
    ) {
        self.show_with_cursor(display, window, target, None, false, phase, label, elapsed_ms);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_with_cursor(
        &self,
        display: Rect,
        window: Option<Rect>,
        target: Option<Rect>,
        cursor: Option<Point>,
        click_ripple: bool,
        phase: OverlayPhase,
        label: impl Into<String>,
        elapsed_ms: u64,
    ) {
        self.show_bot(
            display,
            window,
            target,
            cursor,
            click_ripple,
            None,
            phase,
            label,
            elapsed_ms,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_bot(
        &self,
        display: Rect,
        window: Option<Rect>,
        target: Option<Rect>,
        cursor: Option<Point>,
        click_ripple: bool,
        gaze: Option<Point>,
        phase: OverlayPhase,
        label: impl Into<String>,
        elapsed_ms: u64,
    ) {
        if !self.is_active() {
            return;
        }
        self.send(&OverlayCommand::Show {
            display,
            window,
            target,
            cursor,
            click_ripple,
            gaze,
            phase,
            label: label.into(),
            elapsed_ms,
        });
    }

    pub fn hide(&self) {
        if !self.is_active() {
            return;
        }
        self.send(&OverlayCommand::Hide);
    }
}

pub fn run_overlay_daemon() -> i32 {
    platform::run()
}

fn overlay_disabled() -> bool {
    std::env::var("STARFALL_NO_OVERLAY")
        .ok()
        .is_some_and(|v| is_truthy_flag(&v))
}

fn is_truthy_flag(value: &str) -> bool {
    matches!(value.trim(), "1" | "true" | "TRUE" | "yes" | "YES")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn assert_send_sync_clone<T: Clone + Send + Sync>() {}

    #[test]
    fn round_trip_json_commands_and_phases() {
        let phases = [
            (OverlayPhase::Observing, 0, "\"observing\""),
            (OverlayPhase::Thinking, 1, "\"thinking\""),
            (OverlayPhase::Acting, 2, "\"acting\""),
            (OverlayPhase::SkillReplay, 3, "\"skill_replay\""),
            (OverlayPhase::Confirming, 4, "\"confirming\""),
            (OverlayPhase::Done, 5, "\"done\""),
            (OverlayPhase::Error, 6, "\"error\""),
        ];

        for (phase, code, expected_json) in phases {
            assert_eq!(phase.code(), code);
            let raw = serde_json::to_string(&phase).unwrap();
            assert_eq!(raw, expected_json);
            let parsed: OverlayPhase = serde_json::from_str(&raw).unwrap();
            assert_eq!(parsed, phase);

            let show_full = OverlayCommand::Show {
                display: Rect::new(0, 0, 1512, 982),
                window: Some(Rect::new(40, 60, 1000, 700)),
                target: Some(Rect::new(320, 240, 120, 36)),
                cursor: Some(Point { x: 380, y: 258 }),
                click_ripple: true,
                gaze: Some(Point { x: 240, y: 580 }),
                phase,
                label: "✦ STARFALL · Click \"게시하기\" · 0.4s · Esc×2".to_string(),
                elapsed_ms: 412,
            };
            let line = serde_json::to_string(&show_full).unwrap();
            assert!(!line.contains('\n'));
            let back: OverlayCommand = serde_json::from_str(&line).unwrap();
            assert_eq!(back, show_full);
        }

        let show_minimal = OverlayCommand::Show {
            display: Rect::new(1512, 0, 1920, 1080),
            window: None,
            target: None,
            cursor: None,
            click_ripple: false,
            gaze: None,
            phase: OverlayPhase::Observing,
            label: "Observing".to_string(),
            elapsed_ms: 0,
        };
        let min_line = serde_json::to_string(&show_minimal).unwrap();
        assert!(!min_line.contains("\"cursor\""));
        assert!(!min_line.contains("\"gaze\""));
        assert_eq!(
            serde_json::from_str::<OverlayCommand>(&min_line).unwrap(),
            show_minimal
        );

        let legacy_json = r#"{"type":"show","display":{"x":0,"y":0,"w":1440,"h":900},"phase":"thinking","label":"Thinking"}"#;
        let parsed_legacy: OverlayCommand = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(
            parsed_legacy,
            OverlayCommand::Show {
                display: Rect::new(0, 0, 1440, 900),
                window: None,
                target: None,
                cursor: None,
                click_ripple: false,
                gaze: None,
                phase: OverlayPhase::Thinking,
                label: "Thinking".to_string(),
                elapsed_ms: 0,
            }
        );

        let with_cursor = OverlayCommand::Show {
            display: Rect::new(0, 0, 1440, 900),
            window: None,
            target: None,
            cursor: Some(Point { x: 420, y: 310 }),
            click_ripple: true,
            gaze: Some(Point { x: 200, y: 600 }),
            phase: OverlayPhase::Acting,
            label: "Clicking".to_string(),
            elapsed_ms: 55,
        };
        let cursor_line = serde_json::to_string(&with_cursor).unwrap();
        assert!(cursor_line.contains("\"cursor\":{\"x\":420,\"y\":310}"));
        assert!(cursor_line.contains("\"click_ripple\":true"));
        assert!(cursor_line.contains("\"gaze\":{\"x\":200,\"y\":600}"));
        assert_eq!(
            serde_json::from_str::<OverlayCommand>(&cursor_line).unwrap(),
            with_cursor
        );

        let hide_line = serde_json::to_string(&OverlayCommand::Hide).unwrap();
        assert_eq!(hide_line, "{\"type\":\"hide\"}");
        assert_eq!(
            serde_json::from_str::<OverlayCommand>(&hide_line).unwrap(),
            OverlayCommand::Hide
        );

        let quit_line = serde_json::to_string(&OverlayCommand::Quit).unwrap();
        assert_eq!(quit_line, "{\"type\":\"quit\"}");
        assert_eq!(
            serde_json::from_str::<OverlayCommand>(&quit_line).unwrap(),
            OverlayCommand::Quit
        );
    }

    #[test]
    fn noop_handle_is_safe_and_inactive() {
        assert_send_sync_clone::<OverlayHandle>();
        let handle = OverlayHandle::noop();
        assert!(!handle.is_active());
        handle.show(
            Rect::new(0, 0, 1440, 900),
            None,
            None,
            OverlayPhase::Thinking,
            "Thinking",
            10,
        );
        handle.show_with_cursor(
            Rect::new(0, 0, 1440, 900),
            None,
            None,
            Some(Point { x: 420, y: 310 }),
            true,
            OverlayPhase::Acting,
            "Clicking",
            20,
        );
        handle.hide();
        handle.send(&OverlayCommand::Quit);
        assert!(!handle.is_active());
    }

    #[test]
    fn no_overlay_env_returns_inactive_handle() {
        let _guard = ENV_LOCK.lock().unwrap();
        let prev = std::env::var_os("STARFALL_NO_OVERLAY");
        unsafe {
            std::env::set_var("STARFALL_NO_OVERLAY", "1");
        }
        let handle = OverlayHandle::spawn();
        assert!(!handle.is_active());
        match prev {
            Some(val) => unsafe {
                std::env::set_var("STARFALL_NO_OVERLAY", val);
            },
            None => unsafe {
                std::env::remove_var("STARFALL_NO_OVERLAY");
            },
        }
    }
}
