use serde::{Deserialize, Serialize};
use sf_protocol::{Point, Rect};
use std::io::BufRead;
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
        cursor: Option<Point>,
        #[serde(default)]
        click_ripple: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gaze: Option<Point>,
        phase: OverlayPhase,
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
        self.inner
            .as_deref()
            .is_some_and(platform::PlatformOverlay::is_active)
    }

    pub fn send(&self, cmd: &OverlayCommand) {
        if let Some(inner) = self.inner.as_deref() {
            inner.send(cmd);
        }
    }

    pub fn show_bot(
        &self,
        display: Rect,
        cursor: Option<Point>,
        click_ripple: bool,
        gaze: Option<Point>,
        phase: OverlayPhase,
    ) {
        self.send(&OverlayCommand::Show {
            display,
            cursor,
            click_ripple,
            gaze,
            phase,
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

fn read_commands(input: impl BufRead) -> impl Iterator<Item = OverlayCommand> {
    input
        .split(b'\n')
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice(&line).ok())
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
                cursor: Some(Point { x: 380, y: 258 }),
                click_ripple: true,
                gaze: Some(Point { x: 240, y: 580 }),
                phase,
            };
            let line = serde_json::to_string(&show_full).unwrap();
            assert!(!line.contains('\n'));
            let back: OverlayCommand = serde_json::from_str(&line).unwrap();
            assert_eq!(back, show_full);
        }

        let show_minimal = OverlayCommand::Show {
            display: Rect::new(1512, 0, 1920, 1080),
            cursor: None,
            click_ripple: false,
            gaze: None,
            phase: OverlayPhase::Observing,
        };
        let min_line = serde_json::to_string(&show_minimal).unwrap();
        assert_eq!(
            min_line,
            r#"{"type":"show","display":{"x":1512,"y":0,"w":1920,"h":1080},"click_ripple":false,"phase":"observing"}"#
        );
        assert_eq!(
            serde_json::from_str::<OverlayCommand>(&min_line).unwrap(),
            show_minimal
        );

        let with_cursor = OverlayCommand::Show {
            display: Rect::new(0, 0, 1440, 900),
            cursor: Some(Point { x: 420, y: 310 }),
            click_ripple: true,
            gaze: Some(Point { x: 200, y: 600 }),
            phase: OverlayPhase::Acting,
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
    fn reader_skips_undecodable_lines_and_ends_on_eof() {
        let input: &[u8] = b"\xff\xfe\x00\n\nnot json\n{\"type\":\"hide\"}\r\n{\"type\":\"show\"}\n{\"type\":\"quit\"}\n{\"type\":\"hi";
        assert_eq!(
            read_commands(input).collect::<Vec<_>>(),
            [OverlayCommand::Hide, OverlayCommand::Quit]
        );
    }

    #[test]
    fn noop_handle_is_safe_and_inactive() {
        assert_send_sync_clone::<OverlayHandle>();
        let handle = OverlayHandle::noop();
        assert!(!handle.is_active());
        handle.show_bot(
            Rect::new(0, 0, 1440, 900),
            Some(Point { x: 420, y: 310 }),
            true,
            None,
            OverlayPhase::Acting,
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
