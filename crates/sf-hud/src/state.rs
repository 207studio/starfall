use crate::annotate::{AnnotationMark, AnnotationSession, format_annotation_prompt};
use serde::{Deserialize, Serialize};
use sf_protocol::{Point, Rect, RunState};
use std::sync::atomic::{AtomicU64, Ordering};

pub const DOCK_WIDTH_PX: f32 = 420.0;
pub const MEMO_DRAWER_WIDTH_PX: f32 = 320.0;
pub const DOCK_WITH_MEMO_WIDTH_PX: f32 = DOCK_WIDTH_PX + MEMO_DRAWER_WIDTH_PX;
pub const ANNOTATE_STAGE_DEFAULT_WIDTH_PX: f32 = 1180.0;
pub const ESC_DOUBLE_TAP_WINDOW_MS: i64 = 600;

static NEXT_LOCAL_ID: AtomicU64 = AtomicU64::new(1);

fn next_local_id(prefix: &str) -> String {
    let seq = NEXT_LOCAL_ID.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{seq}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudRunPhase {
    #[default]
    Idle,
    Observing,
    Thinking,
    Acting,
    SkillReplay,
    Confirming,
    Done,
    Error,
}

impl HudRunPhase {
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Observing | Self::Thinking | Self::Acting | Self::SkillReplay | Self::Confirming
        )
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Observing => "Observing",
            Self::Thinking => "Thinking",
            Self::Acting => "Acting",
            Self::SkillReplay => "SkillReplay",
            Self::Confirming => "Confirming",
            Self::Done => "Done",
            Self::Error => "Error",
        }
    }

    pub const fn badge_tone(self) -> i32 {
        match self {
            Self::Idle => 0,
            Self::Observing | Self::Thinking | Self::Acting | Self::SkillReplay => 1,
            Self::Done => 2,
            Self::Confirming | Self::Error => 3,
        }
    }

    pub const fn from_run_state(state: RunState) -> Self {
        match state {
            RunState::Idle | RunState::Paused | RunState::Stopped => Self::Idle,
            RunState::Running => Self::Acting,
            RunState::NeedsConfirmation => Self::Confirming,
            RunState::Done => Self::Done,
            RunState::Failed => Self::Error,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudChatRole {
    User,
    Assistant,
    Step,
    Steer,
    System,
}

impl HudChatRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Step => "step",
            Self::Steer => "steer",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudChatMessage {
    pub id: String,
    pub role: HudChatRole,
    pub text: String,
    pub badge: String,
    pub status: String,
    pub ok: bool,
    pub failed: bool,
}

impl HudChatMessage {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            id: next_local_id("msg"),
            role: HudChatRole::User,
            text: text.into(),
            badge: String::new(),
            status: String::new(),
            ok: false,
            failed: false,
        }
    }

    pub fn steer(text: impl Into<String>) -> Self {
        Self {
            id: next_local_id("steer"),
            role: HudChatRole::Steer,
            text: text.into(),
            badge: "스티어".to_string(),
            status: String::new(),
            ok: false,
            failed: false,
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            id: next_local_id("reply"),
            role: HudChatRole::Assistant,
            text: text.into(),
            badge: "Starfall".to_string(),
            status: String::new(),
            ok: false,
            failed: false,
        }
    }

    pub fn step(
        badge: impl Into<String>,
        text: impl Into<String>,
        status: impl Into<String>,
        ok: bool,
        failed: bool,
    ) -> Self {
        Self {
            id: next_local_id("step"),
            role: HudChatRole::Step,
            text: text.into(),
            badge: badge.into(),
            status: status.into(),
            ok,
            failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudMemoKind {
    Pinned,
    Discovery,
    Annotation,
    Steer,
    #[default]
    Note,
}

impl HudMemoKind {
    pub const fn label_ko(self) -> &'static str {
        match self {
            Self::Pinned => "고정",
            Self::Discovery => "발견",
            Self::Annotation => "주석",
            Self::Steer => "스티어",
            Self::Note => "메모",
        }
    }

    pub fn parse_kind(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pinned" | "고정" => Self::Pinned,
            "discovery" | "발견" => Self::Discovery,
            "annotation" | "주석" => Self::Annotation,
            "steer" | "스티어" => Self::Steer,
            _ => Self::Note,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudMemoItem {
    pub id: String,
    pub kind: HudMemoKind,
    pub text: String,
    pub pinned: bool,
    pub timestamp: String,
}

impl HudMemoItem {
    pub fn new(kind: HudMemoKind, text: impl Into<String>) -> Self {
        Self {
            id: next_local_id("memo"),
            kind,
            text: text.into(),
            pinned: matches!(kind, HudMemoKind::Pinned),
            timestamp: "방금".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudConfirmation {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub risk_label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HudAction {
    RunTask {
        task: String,
        fast: bool,
    },
    Steer {
        text: String,
    },
    Stop,
    Confirm {
        id: String,
        allow: bool,
    },
    AddMemo {
        text: String,
        kind: HudMemoKind,
    },
    TogglePinMemo {
        id: String,
    },
    DeleteMemo {
        id: String,
    },
    OpenAnnotate,
    SendAnnotation {
        marks: Vec<AnnotationMark>,
        note: String,
    },
    ComposerGaze {
        target: Option<Point>,
    },
    ToggleTheme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudSurfaceMode {
    #[default]
    Dock,
    Annotate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub display: Rect,
    pub pointer_x_norm: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HudUpdate {
    SetPhase {
        phase: HudRunPhase,
        detail: String,
    },
    PushMessage(HudChatMessage),
    SetConfirmation(Option<HudConfirmation>),
    SetMemos(Vec<HudMemoItem>),
    EnterAnnotate(HudFrame),
    ExitAnnotate,
}

#[derive(Debug, Clone)]
pub struct HudLaunchConfig {
    pub title: String,
    pub dark: bool,
    pub display_bounds: Rect,
    pub initial_memos: Vec<HudMemoItem>,
    pub initial_messages: Vec<HudChatMessage>,
}

impl Default for HudLaunchConfig {
    fn default() -> Self {
        Self {
            title: "Starfall HUD".to_string(),
            dark: true,
            display_bounds: Rect::new(0, 0, 1920, 1080),
            initial_memos: Vec::new(),
            initial_messages: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HudState {
    pub dark: bool,
    pub phase: HudRunPhase,
    pub fast_mode: bool,
    pub memo_drawer_open: bool,
    pub surface: HudSurfaceMode,
    pub messages: Vec<HudChatMessage>,
    pub memos: Vec<HudMemoItem>,
    pub confirmation: Option<HudConfirmation>,
    pub annotation: AnnotationSession,
    pub display_bounds: Rect,
    pub status_detail: String,
    last_esc_ms: Option<i64>,
}

impl Default for HudState {
    fn default() -> Self {
        Self::from_config(&HudLaunchConfig::default())
    }
}

impl HudState {
    pub fn from_config(config: &HudLaunchConfig) -> Self {
        Self {
            dark: config.dark,
            phase: HudRunPhase::Idle,
            fast_mode: true,
            memo_drawer_open: false,
            surface: HudSurfaceMode::Dock,
            messages: config.initial_messages.clone(),
            memos: config.initial_memos.clone(),
            confirmation: None,
            annotation: AnnotationSession::new(0.25),
            display_bounds: config.display_bounds,
            status_detail: String::new(),
            last_esc_ms: None,
        }
    }

    pub fn target_window_width(&self) -> f32 {
        match self.surface {
            HudSurfaceMode::Annotate => ANNOTATE_STAGE_DEFAULT_WIDTH_PX,
            HudSurfaceMode::Dock if self.memo_drawer_open => DOCK_WITH_MEMO_WIDTH_PX,
            HudSurfaceMode::Dock => DOCK_WIDTH_PX,
        }
    }

    pub fn compose_submit_action(&self, raw_text: &str) -> Option<HudAction> {
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return None;
        }
        if self.phase.is_active() {
            Some(HudAction::Steer {
                text: trimmed.to_string(),
            })
        } else {
            Some(HudAction::RunTask {
                task: trimmed.to_string(),
                fast: self.fast_mode,
            })
        }
    }

    pub fn sorted_memos(&self) -> Vec<HudMemoItem> {
        let mut pinned = Vec::new();
        let mut regular = Vec::new();
        for memo in &self.memos {
            if memo.pinned {
                pinned.push(memo.clone());
            } else {
                regular.push(memo.clone());
            }
        }
        pinned.extend(regular);
        pinned
    }

    pub fn register_escape_tap(&mut self, now_ms: i64) -> bool {
        if self.surface != HudSurfaceMode::Dock || !self.phase.is_active() {
            self.last_esc_ms = None;
            return false;
        }
        if let Some(prev) = self.last_esc_ms
            && now_ms.saturating_sub(prev) <= ESC_DOUBLE_TAP_WINDOW_MS
        {
            self.last_esc_ms = None;
            return true;
        }
        self.last_esc_ms = Some(now_ms);
        false
    }

    pub fn apply_local_action(&mut self, action: &HudAction) {
        match action {
            HudAction::RunTask { task, fast } => {
                self.fast_mode = *fast;
                self.messages.push(HudChatMessage::user(task.clone()));
                self.phase = HudRunPhase::Observing;
                self.status_detail = if *fast {
                    "모드: Fast".to_string()
                } else {
                    "모드: Balanced".to_string()
                };
            }
            HudAction::Steer { text } => {
                self.messages.push(HudChatMessage::steer(text.clone()));
                self.memos
                    .insert(0, HudMemoItem::new(HudMemoKind::Steer, text.clone()));
            }
            HudAction::Stop => {
                self.phase = HudRunPhase::Idle;
                self.confirmation = None;
                self.status_detail = "사용자 요청으로 중지됨".to_string();
                self.messages.push(HudChatMessage::step(
                    "중지",
                    "실행을 중단했어요.",
                    "Stopped",
                    false,
                    true,
                ));
            }
            HudAction::Confirm { id, allow } => {
                if self
                    .confirmation
                    .as_ref()
                    .is_some_and(|pending| pending.id == *id)
                {
                    self.confirmation = None;
                }
                self.phase = if *allow {
                    HudRunPhase::Acting
                } else {
                    HudRunPhase::Idle
                };
                self.messages.push(HudChatMessage::step(
                    "SafetyGate",
                    if *allow {
                        "위험 동작을 허용했어요."
                    } else {
                        "위험 동작을 거절했어요."
                    },
                    if *allow { "Allowed" } else { "Denied" },
                    *allow,
                    !*allow,
                ));
            }
            HudAction::AddMemo { text, kind } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    self.memos.insert(0, HudMemoItem::new(*kind, trimmed));
                }
            }
            HudAction::TogglePinMemo { id } => {
                if let Some(memo) = self.memos.iter_mut().find(|m| m.id == *id) {
                    memo.pinned = !memo.pinned;
                    if memo.pinned && memo.kind == HudMemoKind::Note {
                        memo.kind = HudMemoKind::Pinned;
                    }
                }
            }
            HudAction::DeleteMemo { id } => {
                self.memos.retain(|m| m.id != *id);
            }
            HudAction::OpenAnnotate => {
                self.annotation = AnnotationSession::new(self.annotation.pointer_x_norm);
                self.surface = HudSurfaceMode::Annotate;
            }
            HudAction::SendAnnotation { marks, note } => {
                let prompt = format_annotation_prompt(marks, note, self.display_bounds);
                if self.phase.is_active() {
                    self.messages.push(HudChatMessage::steer(prompt.clone()));
                } else {
                    self.messages.push(HudChatMessage::user(prompt.clone()));
                }
                self.memos
                    .insert(0, HudMemoItem::new(HudMemoKind::Annotation, prompt));
                self.annotation = AnnotationSession::new(self.annotation.pointer_x_norm);
                self.surface = HudSurfaceMode::Dock;
            }
            HudAction::ComposerGaze { .. } => {}
            HudAction::ToggleTheme => {
                self.dark = !self.dark;
            }
        }
    }

    pub fn apply_update(&mut self, update: HudUpdate) {
        match update {
            HudUpdate::SetPhase { phase, detail } => {
                self.phase = phase;
                self.status_detail = detail;
            }
            HudUpdate::PushMessage(message) => {
                self.messages.push(message);
            }
            HudUpdate::SetConfirmation(confirmation) => {
                if confirmation.is_some() {
                    self.phase = HudRunPhase::Confirming;
                }
                self.confirmation = confirmation;
            }
            HudUpdate::SetMemos(memos) => {
                self.memos = memos;
            }
            HudUpdate::EnterAnnotate(frame) => {
                self.display_bounds = frame.display;
                self.annotation = AnnotationSession::new(frame.pointer_x_norm);
                self.surface = HudSurfaceMode::Annotate;
            }
            HudUpdate::ExitAnnotate => {
                self.surface = HudSurfaceMode::Dock;
            }
        }
    }
}

pub trait HudController: Send + Sync + 'static {
    fn on_action(&self, action: HudAction, state: &mut HudState);
}

#[derive(Debug, Default)]
pub struct StandaloneController;

impl HudController for StandaloneController {
    fn on_action(&self, action: HudAction, state: &mut HudState) {
        let is_run = matches!(action, HudAction::RunTask { .. });
        let is_send_annotation = matches!(action, HudAction::SendAnnotation { .. });
        state.apply_local_action(&action);
        if is_run {
            state.messages.push(HudChatMessage::assistant(
                "Standalone HUD 미리보기 모드예요. Wave 2에서 StarfallBrain이 연결되면 실시간 실행이 시작돼요.",
            ));
        } else if is_send_annotation && !state.phase.is_active() {
            state.messages.push(HudChatMessage::assistant(
                "화면 주석 컨텍스트를 채팅과 에이전트 메모에 반영했어요.",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::AnnotationMark;

    #[test]
    fn composer_routes_idle_to_run_task_and_active_to_steer() {
        let mut state = HudState {
            fast_mode: true,
            ..Default::default()
        };

        assert_eq!(state.compose_submit_action("   "), None);
        assert_eq!(
            state.compose_submit_action("사파리에서 로그인해줘"),
            Some(HudAction::RunTask {
                task: "사파리에서 로그인해줘".to_string(),
                fast: true,
            })
        );

        state.phase = HudRunPhase::Acting;
        assert_eq!(
            state.compose_submit_action("비밀번호 대신 패스키 써"),
            Some(HudAction::Steer {
                text: "비밀번호 대신 패스키 써".to_string(),
            })
        );
    }

    #[test]
    fn window_width_tracks_dock_memo_and_annotate_surfaces() {
        let mut state = HudState::default();
        assert_eq!(state.target_window_width(), 420.0);

        state.memo_drawer_open = true;
        assert_eq!(state.target_window_width(), 740.0);

        state.surface = HudSurfaceMode::Annotate;
        assert_eq!(state.target_window_width(), ANNOTATE_STAGE_DEFAULT_WIDTH_PX);
    }

    #[test]
    fn memo_add_pin_sort_and_delete_round_trip() {
        let mut state = HudState::default();
        state.apply_local_action(&HudAction::AddMemo {
            text: "첫 번째 메모".to_string(),
            kind: HudMemoKind::Note,
        });
        state.apply_local_action(&HudAction::AddMemo {
            text: "중요 규칙".to_string(),
            kind: HudMemoKind::Discovery,
        });
        assert_eq!(state.memos.len(), 2);

        let first_id = state.memos[1].id.clone();
        state.apply_local_action(&HudAction::TogglePinMemo {
            id: first_id.clone(),
        });
        let sorted = state.sorted_memos();
        assert!(sorted[0].pinned);
        assert_eq!(sorted[0].id, first_id);

        state.apply_local_action(&HudAction::DeleteMemo { id: first_id });
        assert_eq!(state.memos.len(), 1);
        assert_eq!(state.memos[0].kind, HudMemoKind::Discovery);
    }

    #[test]
    fn esc_double_tap_triggers_stop_only_while_running_in_dock() {
        let mut state = HudState::default();
        assert!(!state.register_escape_tap(1000));
        assert!(!state.register_escape_tap(1200));

        state.phase = HudRunPhase::Thinking;
        assert!(!state.register_escape_tap(2000));
        assert!(!state.register_escape_tap(2700));
        assert!(state.register_escape_tap(3100));

        state.surface = HudSurfaceMode::Annotate;
        assert!(!state.register_escape_tap(4000));
        assert!(!state.register_escape_tap(4100));
    }

    #[test]
    fn send_annotation_emits_formatted_context_to_chat_and_memos() {
        let mut state = HudState {
            display_bounds: Rect::new(0, 0, 1440, 900),
            surface: HudSurfaceMode::Annotate,
            ..Default::default()
        };

        let marks = vec![AnnotationMark::point(1, 0.5, 0.5, "여기 클릭")];
        state.apply_local_action(&HudAction::SendAnnotation {
            marks,
            note: "버튼 색 확인".to_string(),
        });

        assert_eq!(state.surface, HudSurfaceMode::Dock);
        assert_eq!(state.messages.len(), 1);
        assert!(state.messages[0].text.contains("[Annotated Screen Context]"));
        assert!(state.messages[0].text.contains("#1 [point @ (720,450)] 여기 클릭"));
        assert_eq!(state.memos.len(), 1);
        assert_eq!(state.memos[0].kind, HudMemoKind::Annotation);
    }

    #[test]
    fn action_and_phase_serde_and_run_state_mapping() {
        assert_eq!(
            HudRunPhase::from_run_state(RunState::NeedsConfirmation),
            HudRunPhase::Confirming
        );
        assert_eq!(HudRunPhase::from_run_state(RunState::Done), HudRunPhase::Done);
        assert_eq!(
            HudRunPhase::from_run_state(RunState::Failed),
            HudRunPhase::Error
        );

        let action = HudAction::Confirm {
            id: "cf-1".to_string(),
            allow: true,
        };
        let json = serde_json::to_string(&action).unwrap();
        let back: HudAction = serde_json::from_str(&json).unwrap();
        assert_eq!(back, action);
    }
}
