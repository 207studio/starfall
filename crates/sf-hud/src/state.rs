use crate::annotate::{
    AnnotationMark, AnnotationSession, annotation_has_content, format_annotation_prompt,
};
use crate::bubbles::{PinRequest, pin_request, project_bubbles};
use crate::onboarding::{OnboardingAction, OnboardingSnapshot};
use crate::placement::Park;
use serde::{Deserialize, Serialize};
use sf_protocol::{ActionCommand, MouseButton, Point, Rect, RunState, TaskRunStatus};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

pub const ESC_DOUBLE_TAP_WINDOW_MS: i64 = 600;
pub const MAX_RETAINED_MESSAGES: usize = 200;
const LABEL_CHARS: usize = 32;
const PREVIEW_NOTICE: &str = "미리보기 화면이라 실제로 실행하지는 않아요.";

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
    NeedsHuman,
    Stopping,
    Paused,
    Done,
    Error,
}

impl HudRunPhase {
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Observing
                | Self::Thinking
                | Self::Acting
                | Self::SkillReplay
                | Self::Confirming
                | Self::NeedsHuman
                | Self::Stopping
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
            Self::NeedsHuman => "NeedsHuman",
            Self::Stopping => "Stopping",
            Self::Paused => "Paused",
            Self::Done => "Done",
            Self::Error => "Error",
        }
    }

    pub const fn badge_tone(self) -> i32 {
        match self {
            Self::Idle => 0,
            Self::Observing
            | Self::Thinking
            | Self::Acting
            | Self::SkillReplay
            | Self::NeedsHuman
            | Self::Stopping
            | Self::Paused => 1,
            Self::Done => 2,
            Self::Confirming | Self::Error => 3,
        }
    }

    pub const fn from_run_state(state: RunState) -> Self {
        match state {
            RunState::Idle | RunState::Stopped => Self::Idle,
            RunState::Paused => Self::Paused,
            RunState::Running => Self::Acting,
            RunState::NeedsConfirmation => Self::Confirming,
            RunState::NeedsHumanInput => Self::NeedsHuman,
            RunState::Done => Self::Done,
            RunState::Failed => Self::Error,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudConnection {
    Connecting,
    Connected,
    AuthRequired,
    Reconnecting,
}

impl HudConnection {
    pub const fn label_ko(self) -> &'static str {
        match self {
            Self::Connecting => "연결 중",
            Self::Connected => "연결됨",
            Self::AuthRequired => "인증 필요",
            Self::Reconnecting => "재연결 중",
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
    pub const fn is_agent(self) -> bool {
        matches!(self, Self::Assistant | Self::Step | Self::System)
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
    pub memo_id: Option<String>,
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
            memo_id: None,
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
            memo_id: None,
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
            memo_id: None,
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
            memo_id: None,
        }
    }

    pub fn with_memo_id(mut self, memo_id: impl Into<String>) -> Self {
        self.memo_id = Some(memo_id.into());
        self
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudHandoff {
    pub request_id: String,
    pub prompt: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HudRunSnapshot {
    pub run: Option<TaskRunStatus>,
    pub confirmation: Option<HudConfirmation>,
    pub handoff: Option<HudHandoff>,
    pub handoff_known: bool,
}

impl HudRunSnapshot {
    pub fn is_live(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| HudRunPhase::from_run_state(run.state).is_active())
    }

    pub fn controllable_run_id(&self) -> Option<String> {
        self.run
            .as_ref()
            .filter(|run| self.is_live() || run.state == RunState::Paused)
            .map(|run| run.run_id.clone())
    }
}

pub fn run_detail(status: &TaskRunStatus) -> String {
    format!(
        "{} · turn {} · {} cmds",
        status.engine, status.turn, status.commands_executed
    )
}

pub fn run_outcome(status: &TaskRunStatus) -> String {
    if !status.summary.is_empty() {
        status.summary.clone()
    } else if let Some(err) = &status.error {
        format!("오류: {err}")
    } else {
        match status.state {
            RunState::Stopped => "실행이 중단됐어요.".to_string(),
            RunState::Failed => "실행에 실패했어요.".to_string(),
            _ => "실행을 마쳤어요.".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
struct AnnotationDraft {
    id: u64,
    session: AnnotationSession,
    sending: bool,
}

fn shortened(label: &str) -> String {
    let mut chars = label.chars();
    let head: String = chars.by_ref().take(LABEL_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn click_name(button: MouseButton, count: u8) -> &'static str {
    match (button, count) {
        (MouseButton::Right, _) => "오른쪽 클릭",
        (MouseButton::Middle, _) => "가운데 클릭",
        (MouseButton::Left, 2) => "두 번 클릭",
        (MouseButton::Left, 3) => "세 번 클릭",
        (MouseButton::Left, _) => "클릭",
    }
}

fn host_of(url: &str) -> &str {
    let Some((_, rest)) = url.split_once("://") else {
        return url.split([':', '/', '?', '#']).next().unwrap_or_default();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit('@').next().unwrap_or_default()
}

fn shortcut_name(keys: &[String]) -> Option<String> {
    let commanding = keys.iter().any(|key| {
        matches!(
            key.to_ascii_lowercase().as_str(),
            "cmd" | "command" | "meta" | "super" | "win" | "ctrl" | "control" | "alt" | "option"
        )
    });
    let named = keys.iter().all(|key| key.chars().count() > 1);
    (!keys.is_empty() && (commanding || named)).then(|| shortened(&keys.join("+")))
}

pub fn describe_command(command: &ActionCommand) -> String {
    use ActionCommand::*;
    let count_of = |text: &str| text.chars().count();
    match command {
        ClickRef { button, count, .. } => format!("화면 요소 {}", click_name(*button, *count)),
        ClickTarget {
            target,
            button,
            count,
        } => format!("‘{}’ {}", shortened(target), click_name(*button, *count)),
        Click {
            x,
            y,
            button,
            count,
        } => format!("({x}, {y}) {}", click_name(*button, *count)),
        DoubleClick { x, y } => format!("({x}, {y}) 두 번 클릭"),
        TypeRef { text, .. } | Type { text } => format!("글자 {}자 입력", count_of(text)),
        TypeTarget { target, text } => {
            format!("‘{}’에 글자 {}자 입력", shortened(target), count_of(text))
        }
        Paste { text } | PasteRef { text, .. } => format!("글자 {}자 붙여넣기", count_of(text)),
        PasteTarget { target, text } => {
            format!(
                "‘{}’에 글자 {}자 붙여넣기",
                shortened(target),
                count_of(text)
            )
        }
        FocusRef { .. } => "입력 위치 선택".to_string(),
        FocusTarget { target } => format!("‘{}’ 선택", shortened(target)),
        Move { x, y } => format!("({x}, {y})로 포인터 이동"),
        Drag { x1, y1, x2, y2 } => format!("({x1}, {y1})에서 ({x2}, {y2})까지 끌기"),
        Scroll { .. } => "화면 스크롤".to_string(),
        Press { keys } => match shortcut_name(keys) {
            Some(shortcut) => format!("{shortcut} 누르기"),
            None => "키 누르기".to_string(),
        },
        Hold { .. } => "키 누른 채 유지".to_string(),
        Release { .. } => "키 놓기".to_string(),
        HoldMouse { .. } => "마우스 버튼 누른 채 유지".to_string(),
        ReleaseMouse => "마우스 버튼 놓기".to_string(),
        Wait { .. } => "잠시 기다리기".to_string(),
        Inspect { .. } => "화면 자세히 보기".to_string(),
        Say { .. } => "메시지 전하기".to_string(),
        Note { .. } => "메모 남기기".to_string(),
        OpenApp { app } => format!("‘{}’ 앱 열기", shortened(app)),
        FocusApp { app } => format!("‘{}’ 앱으로 전환", shortened(app)),
        OpenUrl { url } => format!("웹 페이지 열기 · {}", shortened(host_of(url))),
        Shell { .. } => "터미널 명령 실행".to_string(),
        FillSecret { origin, .. } => format!("저장된 인증 정보 입력 · {}", shortened(origin)),
        Screenshot => "화면 캡처".to_string(),
        AskUser { .. } => "직접 입력 요청".to_string(),
        Fail { .. } => "작업 중단".to_string(),
        Done { .. } => "작업 마무리".to_string(),
    }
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
    ToggleBubbles,
    TogglePinBubble {
        id: String,
    },
    DismissBubble {
        id: String,
    },
    DismissAllBubbles,
    OpenAnnotate,
    SendAnnotation {
        marks: Vec<AnnotationMark>,
        note: String,
    },
    ComposerGaze {
        target: Option<Point>,
    },
    ToggleTheme,
    ResumeRun,
    ResumeHumanInput {
        request_id: String,
        completed: bool,
    },
    OpenOnboarding,
    Onboarding {
        step: OnboardingAction,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudSurfaceMode {
    #[default]
    Dock,
    Capturing,
    Annotate,
    Onboarding,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub display: Rect,
    pub pointer_x_norm: f32,
}

impl HudFrame {
    pub fn live_backdrop(display: Rect) -> Self {
        Self {
            width: 0,
            height: 0,
            rgba: Vec::new(),
            display,
            pointer_x_norm: 0.25,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HudUpdate {
    SetPhase {
        phase: HudRunPhase,
        detail: String,
    },
    PushMessage(HudChatMessage),
    SetConfirmation(Option<HudConfirmation>),
    SetHandoff(Option<HudHandoff>),
    SetOnboarding(Option<OnboardingSnapshot>),
    SetMemos(Vec<HudMemoItem>),
    MergeMemos(Vec<HudMemoItem>),
    EnterAnnotate(HudFrame),
    ExitAnnotate,
    SetConnection(HudConnection),
    SyncRun(Box<HudRunSnapshot>),
    StopConfirmed,
    StopFailed {
        message: String,
    },
    ConfirmAnswered {
        id: String,
        allow: bool,
    },
    ConfirmFailed {
        id: String,
        message: String,
    },
    HandoffAnswered {
        request_id: String,
    },
    HandoffNotice {
        message: String,
    },
    PinSaved {
        message_id: String,
        memo: HudMemoItem,
    },
    PinFailed {
        message_id: String,
        message: String,
    },
    AnnotationSettled {
        id: u64,
        delivered: bool,
    },
}

#[derive(Debug, Clone)]
pub struct HudLaunchConfig {
    pub title: String,
    pub dark: bool,
    pub display_bounds: Rect,
    pub displays: Vec<Rect>,
    pub initial_memos: Vec<HudMemoItem>,
    pub initial_messages: Vec<HudChatMessage>,
    pub onboarding: Option<OnboardingSnapshot>,
    pub handoff: Option<HudHandoff>,
    pub connection: Option<HudConnection>,
    pub setup_available: bool,
}

impl Default for HudLaunchConfig {
    fn default() -> Self {
        Self {
            title: "Starfall HUD".to_string(),
            dark: true,
            display_bounds: Rect::new(0, 0, 1920, 1080),
            displays: Vec::new(),
            initial_memos: Vec::new(),
            initial_messages: Vec::new(),
            onboarding: None,
            handoff: None,
            connection: None,
            setup_available: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HudState {
    pub dark: bool,
    pub phase: HudRunPhase,
    pub fast_mode: bool,
    pub bubbles_open: bool,
    pub bubbles_unread: bool,
    pub surface: HudSurfaceMode,
    pub messages: Vec<HudChatMessage>,
    pub memos: Vec<HudMemoItem>,
    pub confirmation: Option<HudConfirmation>,
    pub handoff: Option<HudHandoff>,
    pub onboarding: Option<OnboardingSnapshot>,
    pub annotation: AnnotationSession,
    pub display_bounds: Rect,
    pub displays: Vec<Rect>,
    pub bar_anchor: Option<Point>,
    pub bar_placed: Option<Point>,
    pub status_detail: String,
    pub handoff_notice: String,
    pub confirm_notice: String,
    pub connection: Option<HudConnection>,
    pub setup_available: bool,
    pub(crate) onboarding_shown: Option<OnboardingSnapshot>,
    pub(crate) card_anchor: Option<Point>,
    pub(crate) card_placed: Option<Point>,
    pub(crate) shielded: bool,
    pub(crate) shield_veil: bool,
    pub(crate) ghosted: bool,
    pub(crate) run_in_progress: bool,
    pub(crate) park: Option<Park>,
    pub(crate) moving_until: Option<Instant>,
    last_esc_ms: Option<i64>,
    phase_before_stop: Option<HudRunPhase>,
    confirming: Option<String>,
    handoff_sending: bool,
    pinning: HashSet<String>,
    unpinned_memos: HashSet<String>,
    annotation_draft: Option<AnnotationDraft>,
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
            phase: if config.handoff.is_some() {
                HudRunPhase::NeedsHuman
            } else {
                HudRunPhase::Idle
            },
            fast_mode: true,
            bubbles_open: false,
            bubbles_unread: false,
            surface: if config.onboarding.is_some() {
                HudSurfaceMode::Onboarding
            } else {
                HudSurfaceMode::Dock
            },
            messages: config.initial_messages.clone(),
            memos: config.initial_memos.clone(),
            confirmation: None,
            handoff: config.handoff.clone(),
            onboarding: config.onboarding.clone(),
            annotation: AnnotationSession::new(0.25),
            display_bounds: config.display_bounds,
            displays: config.displays.clone(),
            bar_anchor: None,
            bar_placed: None,
            status_detail: String::new(),
            handoff_notice: String::new(),
            confirm_notice: String::new(),
            connection: config.connection,
            setup_available: config.setup_available,
            onboarding_shown: None,
            card_anchor: None,
            card_placed: None,
            shielded: false,
            shield_veil: false,
            ghosted: false,
            run_in_progress: false,
            park: None,
            moving_until: None,
            last_esc_ms: None,
            phase_before_stop: None,
            confirming: None,
            handoff_sending: false,
            pinning: HashSet::new(),
            unpinned_memos: HashSet::new(),
            annotation_draft: None,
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

    pub fn begin_stop(&mut self) -> bool {
        if !self.phase.is_active() || self.phase == HudRunPhase::Stopping {
            return false;
        }
        self.phase_before_stop = Some(self.phase);
        self.phase = HudRunPhase::Stopping;
        self.status_detail = "중지를 요청했어요".to_string();
        true
    }

    fn fail_stop(&mut self, message: String) {
        if self.phase != HudRunPhase::Stopping {
            return;
        }
        self.phase = self.phase_before_stop.take().unwrap_or(HudRunPhase::Acting);
        self.status_detail = message.clone();
        self.notify(message);
    }

    pub fn begin_confirm(&mut self, id: &str) -> bool {
        let pending = self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.id == id);
        if !pending || self.confirming.is_some() {
            return false;
        }
        self.confirming = Some(id.to_string());
        self.confirm_notice = "응답을 전달하는 중이에요.".to_string();
        true
    }

    pub fn begin_handoff_answer(&mut self, request_id: &str) -> bool {
        let pending = self
            .handoff
            .as_ref()
            .is_some_and(|pending| pending.request_id == request_id);
        if !pending || self.handoff_sending {
            return false;
        }
        self.handoff_sending = true;
        self.handoff_notice = "응답을 전달하는 중이에요.".to_string();
        true
    }

    pub fn begin_pin(&mut self, message_id: &str) -> bool {
        self.pinning.insert(message_id.to_string())
    }

    pub fn stash_annotation(&mut self, marks: &[AnnotationMark], note: &str) -> u64 {
        let id = NEXT_LOCAL_ID.fetch_add(1, Ordering::Relaxed);
        let mut session = self.annotation.clone();
        session.marks = marks.to_vec();
        session.summary_note = note.to_string();
        session.confirm_close = false;
        self.annotation_draft = Some(AnnotationDraft {
            id,
            session,
            sending: true,
        });
        id
    }

    fn notify(&mut self, text: String) {
        self.apply_update(HudUpdate::PushMessage(HudChatMessage::assistant(text)));
    }

    fn set_confirmation(&mut self, confirmation: Option<HudConfirmation>) {
        let same = match (&self.confirmation, &confirmation) {
            (Some(shown), Some(next)) => shown.id == next.id,
            _ => false,
        };
        if !same {
            self.confirm_notice.clear();
        }
        self.confirmation = confirmation;
    }

    fn record_confirmation(&mut self, allow: bool) {
        self.push_message(HudChatMessage::step(
            "SafetyGate",
            if allow {
                "위험 동작을 허용했어요."
            } else {
                "위험 동작을 거절했어요."
            },
            if allow { "Allowed" } else { "Denied" },
            allow,
            !allow,
        ));
    }

    fn sync_run(&mut self, snapshot: HudRunSnapshot) {
        let tracked = self.phase.is_active() || self.phase == HudRunPhase::Paused;
        let Some(run) = snapshot.run else {
            self.set_confirmation(None);
            if tracked {
                self.set_phase(HudRunPhase::Idle);
                self.status_detail.clear();
            }
            return;
        };
        let phase = HudRunPhase::from_run_state(run.state);
        if !phase.is_active() {
            self.set_confirmation(None);
            if tracked && phase != HudRunPhase::Paused {
                self.notify(run_outcome(&run));
            }
            if tracked || phase == HudRunPhase::Paused {
                self.set_phase(phase);
                self.status_detail = run_detail(&run);
            }
            return;
        }
        let shown = self.confirmation.clone();
        let confirmation = snapshot.confirmation.map(|pending| match shown {
            Some(shown) if shown.id == pending.id => shown,
            _ => pending,
        });
        let keeps_handoff =
            phase == HudRunPhase::NeedsHuman && !snapshot.handoff_known && self.handoff.is_some();
        if !keeps_handoff && self.handoff != snapshot.handoff {
            self.clear_handoff();
            self.handoff = snapshot.handoff;
        }
        self.handoff_sending = false;
        self.set_phase(if confirmation.is_some() {
            HudRunPhase::Confirming
        } else if self.handoff.is_some() {
            HudRunPhase::NeedsHuman
        } else {
            phase
        });
        self.set_confirmation(confirmation);
        if self.phase != HudRunPhase::Stopping {
            self.status_detail = run_detail(&run);
        }
    }

    fn merge_memos(&mut self, mut incoming: Vec<HudMemoItem>) {
        for memo in &mut incoming {
            if self.unpinned_memos.contains(&memo.id) {
                mark_pinned(memo, false);
            }
        }
        let mut merged: Vec<HudMemoItem> = self
            .memos
            .drain(..)
            .filter(|memo| {
                memo.pinned
                    && !incoming.iter().any(|fresh| {
                        fresh.id == memo.id || (fresh.pinned && fresh.text == memo.text)
                    })
            })
            .collect();
        merged.append(&mut incoming);
        self.memos = merged;
        self.close_stack_if_empty();
    }

    fn set_phase(&mut self, phase: HudRunPhase) {
        if self.phase == HudRunPhase::Stopping && phase.is_active() {
            self.phase_before_stop = Some(phase);
            return;
        }
        if !self.phase.is_active() && phase.is_active() {
            self.bubbles_open = false;
            self.run_in_progress = true;
        }
        if !phase.is_active() {
            self.run_in_progress = false;
        }
        if matches!(
            phase,
            HudRunPhase::Idle | HudRunPhase::Paused | HudRunPhase::Done | HudRunPhase::Error
        ) {
            self.clear_handoff();
            self.phase_before_stop = None;
        }
        self.phase = phase;
    }

    fn clear_handoff(&mut self) {
        self.handoff = None;
        self.handoff_notice.clear();
        self.handoff_sending = false;
    }

    pub fn bubble_count(&self) -> usize {
        project_bubbles(self).len()
    }

    pub fn close_stack_if_empty(&mut self) {
        if self.bubble_count() == 0 {
            self.bubbles_open = false;
            self.bubbles_unread = false;
        }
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
                self.push_message(HudChatMessage::user(task.clone()));
                self.clear_handoff();
                self.set_phase(HudRunPhase::Observing);
                self.status_detail = if *fast {
                    "모드: Fast".to_string()
                } else {
                    "모드: Balanced".to_string()
                };
            }
            HudAction::Steer { text } => {
                self.push_message(HudChatMessage::steer(text.clone()));
                self.memos
                    .insert(0, HudMemoItem::new(HudMemoKind::Steer, text.clone()));
            }
            HudAction::Stop => {
                self.set_phase(HudRunPhase::Idle);
                self.set_confirmation(None);
                self.status_detail = "사용자 요청으로 중지됨".to_string();
                self.push_message(HudChatMessage::step(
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
                    self.set_confirmation(None);
                }
                self.set_phase(if *allow {
                    HudRunPhase::Acting
                } else {
                    HudRunPhase::Thinking
                });
                self.record_confirmation(*allow);
            }
            HudAction::AddMemo { text, kind } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    self.memos.insert(0, HudMemoItem::new(*kind, trimmed));
                }
            }
            HudAction::ToggleBubbles => {
                self.bubbles_open = !self.bubbles_open;
                self.bubbles_unread = false;
            }
            HudAction::TogglePinBubble { id } => self.toggle_pin_bubble(id),
            HudAction::DismissBubble { id } => self.dismiss_bubble(id),
            HudAction::DismissAllBubbles => self.dismiss_all_bubbles(),
            HudAction::OpenAnnotate => {
                if self.surface == HudSurfaceMode::Dock {
                    self.annotation = AnnotationSession::new(self.annotation.pointer_x_norm);
                    self.surface = HudSurfaceMode::Capturing;
                }
            }
            HudAction::SendAnnotation { marks, note } => {
                if !annotation_has_content(marks, note) {
                    return;
                }
                let prompt = format_annotation_prompt(marks, note, self.display_bounds);
                if self.phase.is_active() {
                    self.push_message(HudChatMessage::steer(prompt.clone()));
                } else {
                    self.push_message(HudChatMessage::user(prompt.clone()));
                    self.set_phase(HudRunPhase::Observing);
                }
                self.memos
                    .insert(0, HudMemoItem::new(HudMemoKind::Annotation, prompt));
                self.annotation = AnnotationSession::new(self.annotation.pointer_x_norm);
                self.surface = HudSurfaceMode::Dock;
            }
            HudAction::ComposerGaze { .. }
            | HudAction::OpenOnboarding
            | HudAction::Onboarding { .. } => {}
            HudAction::ResumeRun => {
                if self.phase == HudRunPhase::Paused {
                    self.set_phase(HudRunPhase::Thinking);
                    self.status_detail = "이어서 진행하는 중".to_string();
                }
            }
            HudAction::ResumeHumanInput { .. } => {
                self.clear_handoff();
                if self.phase == HudRunPhase::NeedsHuman {
                    self.set_phase(HudRunPhase::Thinking);
                }
            }
            HudAction::ToggleTheme => {
                self.dark = !self.dark;
            }
        }
    }

    pub fn apply_update(&mut self, update: HudUpdate) {
        match update {
            HudUpdate::SetPhase { phase, detail } => {
                self.set_phase(phase);
                self.status_detail = detail;
            }
            HudUpdate::PushMessage(message) => {
                let id = message.id.clone();
                self.push_message(message);
                if !self.bubbles_open && self.has_agent_bubble(&id) {
                    self.bubbles_unread = true;
                }
            }
            HudUpdate::SetConfirmation(confirmation) => {
                if confirmation.is_some() {
                    self.set_phase(HudRunPhase::Confirming);
                } else if self.phase == HudRunPhase::Confirming {
                    self.set_phase(HudRunPhase::Idle);
                }
                self.set_confirmation(confirmation);
            }
            HudUpdate::SetHandoff(handoff) => {
                if handoff.is_some() && self.handoff == handoff {
                    return;
                }
                self.clear_handoff();
                if handoff.is_some() {
                    self.set_phase(HudRunPhase::NeedsHuman);
                    self.handoff = handoff;
                }
            }
            HudUpdate::SetOnboarding(onboarding) => {
                if onboarding.is_some() && self.phase.is_active() {
                    return;
                }
                self.surface = if onboarding.is_some() {
                    HudSurfaceMode::Onboarding
                } else {
                    HudSurfaceMode::Dock
                };
                self.onboarding = onboarding;
            }
            HudUpdate::SetMemos(memos) => {
                self.memos = memos;
                self.close_stack_if_empty();
            }
            HudUpdate::MergeMemos(memos) => self.merge_memos(memos),
            HudUpdate::EnterAnnotate(frame) => {
                if self.surface == HudSurfaceMode::Capturing {
                    self.display_bounds = frame.display;
                    self.annotation = match self.annotation_draft.take_if(|draft| !draft.sending) {
                        Some(draft) => draft.session,
                        None => AnnotationSession::new(frame.pointer_x_norm),
                    };
                    self.surface = HudSurfaceMode::Annotate;
                }
            }
            HudUpdate::ExitAnnotate => {
                self.surface = HudSurfaceMode::Dock;
            }
            HudUpdate::SetConnection(connection) => self.connection = Some(connection),
            HudUpdate::SyncRun(snapshot) => self.sync_run(*snapshot),
            HudUpdate::StopConfirmed => {
                if self.phase == HudRunPhase::Stopping {
                    self.apply_local_action(&HudAction::Stop);
                }
            }
            HudUpdate::StopFailed { message } => self.fail_stop(message),
            HudUpdate::ConfirmAnswered { id, allow } => {
                if self.confirming.take_if(|pending| *pending == id).is_none() {
                    return;
                }
                if self
                    .confirmation
                    .as_ref()
                    .is_some_and(|pending| pending.id == id)
                {
                    self.apply_local_action(&HudAction::Confirm { id, allow });
                } else {
                    self.record_confirmation(allow);
                }
            }
            HudUpdate::ConfirmFailed { id, message } => {
                self.confirming.take_if(|pending| *pending == id);
                if self
                    .confirmation
                    .as_ref()
                    .is_some_and(|pending| pending.id == id)
                {
                    self.confirm_notice = message.clone();
                }
                self.notify(message);
            }
            HudUpdate::HandoffAnswered { request_id } => {
                if self
                    .handoff
                    .as_ref()
                    .is_some_and(|pending| pending.request_id == request_id)
                {
                    self.apply_local_action(&HudAction::ResumeHumanInput {
                        request_id,
                        completed: true,
                    });
                }
            }
            HudUpdate::HandoffNotice { message } => {
                self.handoff_sending = false;
                if self.handoff.is_some() {
                    self.handoff_notice = message;
                } else {
                    self.notify(message);
                }
            }
            HudUpdate::PinSaved { message_id, memo } => {
                self.pinning.remove(&message_id);
                self.messages.retain(|message| message.id != message_id);
                if !self.memos.iter().any(|known| known.id == memo.id) {
                    self.memos.insert(0, memo);
                }
            }
            HudUpdate::PinFailed {
                message_id,
                message,
            } => {
                self.pinning.remove(&message_id);
                self.notify(message);
            }
            HudUpdate::AnnotationSettled { id, delivered } => {
                if delivered {
                    self.annotation_draft.take_if(|draft| draft.id == id);
                } else if let Some(draft) = &mut self.annotation_draft
                    && draft.id == id
                {
                    draft.sending = false;
                }
            }
        }
    }

    fn push_message(&mut self, message: HudChatMessage) {
        self.messages.push(message);
        let excess = self.messages.len().saturating_sub(MAX_RETAINED_MESSAGES);
        self.messages.drain(..excess);
    }

    fn has_agent_bubble(&self, message_id: &str) -> bool {
        self.messages
            .iter()
            .any(|message| message.id == message_id && message.role.is_agent())
            && project_bubbles(self)
                .iter()
                .any(|bubble| bubble.id == message_id)
    }

    fn toggle_pin_bubble(&mut self, bubble_id: &str) {
        match pin_request(self, bubble_id) {
            Some(PinRequest::Create { message_id, text }) => {
                self.messages.retain(|message| message.id != message_id);
                self.memos
                    .insert(0, HudMemoItem::new(HudMemoKind::Pinned, text));
            }
            Some(PinRequest::Repin {
                message_id,
                memo_id,
            }) => {
                self.messages.retain(|message| message.id != message_id);
                self.set_memo_pinned(&memo_id, true);
            }
            Some(PinRequest::Unpin { memo_id, text }) => {
                self.set_memo_pinned(&memo_id, false);
                self.messages
                    .retain(|message| message.memo_id.as_deref() != Some(memo_id.as_str()));
                self.push_message(HudChatMessage::assistant(text).with_memo_id(memo_id));
            }
            None => {}
        }
    }

    fn set_memo_pinned(&mut self, memo_id: &str, pinned: bool) {
        if let Some(memo) = self.memos.iter_mut().find(|memo| memo.id == memo_id) {
            mark_pinned(memo, pinned);
        }
        if pinned {
            self.unpinned_memos.remove(memo_id);
        } else {
            self.unpinned_memos.insert(memo_id.to_string());
        }
    }

    fn dismiss_bubble(&mut self, bubble_id: &str) {
        match pin_request(self, bubble_id) {
            Some(PinRequest::Unpin { memo_id, .. }) => {
                self.set_memo_pinned(&memo_id, false);
                self.messages
                    .retain(|message| message.memo_id.as_deref() != Some(memo_id.as_str()));
            }
            Some(PinRequest::Create { message_id, .. } | PinRequest::Repin { message_id, .. }) => {
                self.messages.retain(|message| message.id != message_id);
            }
            None => {}
        }
        self.close_stack_if_empty();
    }

    fn dismiss_all_bubbles(&mut self) {
        self.messages.retain(|message| !message.role.is_agent());
        self.close_stack_if_empty();
    }
}

fn mark_pinned(memo: &mut HudMemoItem, pinned: bool) {
    memo.pinned = pinned;
    memo.kind = match (memo.kind, pinned) {
        (HudMemoKind::Note, true) => HudMemoKind::Pinned,
        (HudMemoKind::Pinned, false) => HudMemoKind::Note,
        (kind, _) => kind,
    };
}

pub trait HudController: Send + Sync + 'static {
    fn on_action(&self, action: HudAction, state: &mut HudState);

    fn may_quit(&self, _state: &mut HudState) -> bool {
        true
    }
}

#[derive(Debug, Default)]
pub struct StandaloneController;

impl HudController for StandaloneController {
    fn on_action(&self, action: HudAction, state: &mut HudState) {
        let is_run = matches!(action, HudAction::RunTask { .. });
        let is_send_annotation = matches!(action, HudAction::SendAnnotation { .. });
        let is_open_annotate = matches!(action, HudAction::OpenAnnotate);
        let was_running = state.phase.is_active();
        state.apply_local_action(&action);
        if let HudAction::Onboarding { step } = &action {
            preview_setup_step(step, state);
        } else if matches!(action, HudAction::ResumeHumanInput { .. }) {
            state.apply_update(HudUpdate::SetPhase {
                phase: HudRunPhase::Idle,
                detail: String::new(),
            });
            state.apply_update(HudUpdate::PushMessage(HudChatMessage::assistant(
                PREVIEW_NOTICE,
            )));
        } else if is_open_annotate {
            state.apply_update(HudUpdate::EnterAnnotate(HudFrame::live_backdrop(
                state.display_bounds,
            )));
        } else if is_run {
            state.apply_update(HudUpdate::PushMessage(HudChatMessage::assistant(
                "지금은 미리보기 모드라 작업을 실제로 실행하지는 않아요.",
            )));
        } else if is_send_annotation && !was_running {
            state.apply_update(HudUpdate::PushMessage(HudChatMessage::assistant(
                "화면 주석 컨텍스트를 채팅과 에이전트 메모에 반영했어요.",
            )));
        }
    }
}

fn preview_setup_step(step: &OnboardingAction, state: &mut HudState) {
    if matches!(step, OnboardingAction::Finish | OnboardingAction::Skip) {
        state.apply_update(HudUpdate::SetOnboarding(None));
        return;
    }
    let Some(mut snapshot) = state.onboarding.clone() else {
        return;
    };
    match step {
        OnboardingAction::SelectEngine { id } => {
            for engine in &mut snapshot.engines {
                engine.selected = engine.id == *id;
            }
        }
        _ => snapshot.notice = PREVIEW_NOTICE.to_string(),
    }
    state.apply_update(HudUpdate::SetOnboarding(Some(snapshot)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::AnnotationMark;
    use crate::bubbles::BubbleTone;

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
        assert_eq!(state.phase, HudRunPhase::Observing);
        assert_eq!(state.messages.len(), 1);
        assert!(
            state.messages[0]
                .text
                .contains("[Annotated Screen Context]")
        );
        assert!(
            state.messages[0]
                .text
                .contains("#1 [point @ (720,450)] 여기 클릭")
        );
        assert_eq!(state.memos.len(), 1);
        assert_eq!(state.memos[0].kind, HudMemoKind::Annotation);
    }

    #[test]
    fn action_and_phase_serde_and_run_state_mapping() {
        assert_eq!(
            HudRunPhase::from_run_state(RunState::NeedsConfirmation),
            HudRunPhase::Confirming
        );
        assert_eq!(
            HudRunPhase::from_run_state(RunState::Done),
            HudRunPhase::Done
        );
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

    fn state_with_messages(messages: Vec<HudChatMessage>) -> HudState {
        HudState {
            messages,
            ..Default::default()
        }
    }

    fn bubble_texts(state: &HudState) -> Vec<String> {
        project_bubbles(state)
            .into_iter()
            .map(|bubble| bubble.text)
            .collect()
    }

    fn push(state: &mut HudState, message: HudChatMessage) {
        state.apply_update(HudUpdate::PushMessage(message));
    }

    #[test]
    fn toggling_bubbles_opens_closes_and_clears_unread() {
        let mut state = HudState::default();
        push(&mut state, HudChatMessage::assistant("답변"));
        assert!(state.bubbles_unread);

        state.apply_local_action(&HudAction::ToggleBubbles);
        assert!(state.bubbles_open);
        assert!(!state.bubbles_unread);

        state.apply_local_action(&HudAction::ToggleBubbles);
        assert!(!state.bubbles_open);
    }

    #[test]
    fn an_empty_stack_still_opens_to_reach_the_utility_capsule() {
        let mut state = HudState::default();
        state.apply_local_action(&HudAction::ToggleBubbles);
        assert!(state.bubbles_open);
    }

    #[test]
    fn unread_is_raised_only_by_visible_agent_messages_while_closed() {
        let mut state = HudState::default();
        push(&mut state, HudChatMessage::user("내 말"));
        push(&mut state, HudChatMessage::steer("조정"));
        push(&mut state, HudChatMessage::assistant("   "));
        assert!(!state.bubbles_unread);

        push(
            &mut state,
            HudChatMessage::step("#1 click", "완료", "ax", true, false),
        );
        assert!(state.bubbles_unread);

        state.apply_local_action(&HudAction::ToggleBubbles);
        push(&mut state, HudChatMessage::assistant("열려 있을 때"));
        assert!(!state.bubbles_unread);
    }

    #[test]
    fn setting_memos_never_marks_unread_and_closes_an_emptied_stack() {
        let mut state = HudState::default();
        let memo = HudMemoItem::new(HudMemoKind::Pinned, "고정");
        state.apply_update(HudUpdate::SetMemos(vec![memo]));
        assert!(!state.bubbles_unread);

        state.apply_local_action(&HudAction::ToggleBubbles);
        state.apply_update(HudUpdate::SetMemos(Vec::new()));
        assert!(!state.bubbles_open);
    }

    #[test]
    fn retained_messages_are_capped_by_dropping_the_oldest() {
        let mut state = HudState::default();
        for index in 0..MAX_RETAINED_MESSAGES + 5 {
            push(&mut state, HudChatMessage::assistant(format!("{index}")));
        }
        assert_eq!(state.messages.len(), MAX_RETAINED_MESSAGES);
        assert_eq!(state.messages[0].text, "5");
        assert!(state.bubbles_unread);
    }

    #[test]
    fn pinning_a_reply_keeps_its_text_and_unpinning_restores_it() {
        let reply = HudChatMessage::assistant("기억해 둘 답변");
        let reply_id = reply.id.clone();
        let mut state = state_with_messages(vec![reply]);

        state.apply_local_action(&HudAction::TogglePinBubble { id: reply_id });
        let pinned = project_bubbles(&state);
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].tone, BubbleTone::Pin);
        assert_eq!(pinned[0].text, "기억해 둘 답변");

        let memo_id = pinned[0].id.clone();
        state.apply_local_action(&HudAction::TogglePinBubble {
            id: memo_id.clone(),
        });
        let restored = project_bubbles(&state);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].tone, BubbleTone::Reply);
        assert_eq!(state.messages[0].memo_id.as_deref(), Some(memo_id.as_str()));
        assert_eq!(state.memos[0].kind, HudMemoKind::Note);

        state.apply_local_action(&HudAction::TogglePinBubble {
            id: restored[0].id.clone(),
        });
        assert_eq!(state.memos.len(), 1);
        assert!(state.memos[0].pinned);
        assert!(state.messages.is_empty());
        assert_eq!(state.bubble_count(), 1);
    }

    #[test]
    fn dismissing_a_pinned_bubble_unpins_and_keeps_the_memo() {
        let memo = HudMemoItem::new(HudMemoKind::Pinned, "고정 메모");
        let memo_id = memo.id.clone();
        let mut state = HudState {
            memos: vec![memo],
            bubbles_open: true,
            ..Default::default()
        };

        state.apply_local_action(&HudAction::DismissBubble { id: memo_id });
        assert_eq!(state.memos.len(), 1);
        assert!(!state.memos[0].pinned);
        assert_eq!(state.bubble_count(), 0);
        assert!(!state.bubbles_open);
    }

    #[test]
    fn dismissing_one_reply_leaves_the_stack_open_for_the_rest() {
        let first = HudChatMessage::assistant("하나");
        let first_id = first.id.clone();
        let mut state = state_with_messages(vec![first, HudChatMessage::assistant("둘")]);
        state.bubbles_open = true;

        state.apply_local_action(&HudAction::DismissBubble { id: first_id });
        assert_eq!(bubble_texts(&state), ["둘"]);
        assert!(state.bubbles_open);
    }

    #[test]
    fn dismiss_and_pin_ignore_unknown_and_owner_message_ids() {
        let own = HudChatMessage::user("내 말");
        let own_id = own.id.clone();
        let mut state = state_with_messages(vec![own]);

        for id in [own_id, "missing".to_string()] {
            state.apply_local_action(&HudAction::DismissBubble { id: id.clone() });
            state.apply_local_action(&HudAction::TogglePinBubble { id });
        }
        assert_eq!(state.messages.len(), 1);
        assert!(state.memos.is_empty());
    }

    #[test]
    fn dismiss_all_keeps_pinned_memos_and_owner_messages() {
        let mut state = state_with_messages(vec![
            HudChatMessage::user("내 말"),
            HudChatMessage::steer("조정"),
            HudChatMessage::assistant("답"),
            HudChatMessage::step("#1", "완료", "ax", true, false),
        ]);
        state.memos = vec![HudMemoItem::new(HudMemoKind::Pinned, "고정")];
        state.bubbles_open = true;

        state.apply_local_action(&HudAction::DismissAllBubbles);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(bubble_texts(&state), ["고정"]);
        assert!(state.bubbles_open);

        state.memos.clear();
        state.apply_local_action(&HudAction::DismissAllBubbles);
        assert!(!state.bubbles_open);
    }

    #[test]
    fn clearing_a_confirmation_only_leaves_the_confirming_phase() {
        let mut state = HudState::default();
        state.apply_update(HudUpdate::SetConfirmation(Some(HudConfirmation {
            id: "cf".to_string(),
            title: "t".to_string(),
            detail: "d".to_string(),
            risk_label: "r".to_string(),
        })));
        assert_eq!(state.phase, HudRunPhase::Confirming);

        state.apply_update(HudUpdate::SetConfirmation(None));
        assert_eq!(state.phase, HudRunPhase::Idle);
        assert!(state.confirmation.is_none());

        state.phase = HudRunPhase::Done;
        state.apply_update(HudUpdate::SetConfirmation(None));
        assert_eq!(state.phase, HudRunPhase::Done);
    }

    #[test]
    fn annotate_surface_moves_from_dock_through_capturing_and_back() {
        let mut state = HudState::default();
        state.apply_local_action(&HudAction::OpenAnnotate);
        assert_eq!(state.surface, HudSurfaceMode::Capturing);

        state.apply_update(HudUpdate::EnterAnnotate(HudFrame::live_backdrop(
            state.display_bounds,
        )));
        assert_eq!(state.surface, HudSurfaceMode::Annotate);

        state.apply_update(HudUpdate::ExitAnnotate);
        assert_eq!(state.surface, HudSurfaceMode::Dock);
    }

    #[test]
    fn reopening_annotate_keeps_existing_marks() {
        let mut state = HudState::default();
        state.apply_local_action(&HudAction::OpenAnnotate);
        state.apply_update(HudUpdate::EnterAnnotate(HudFrame::live_backdrop(
            state.display_bounds,
        )));
        state
            .annotation
            .marks
            .push(AnnotationMark::point(1, 0.5, 0.5, "표시"));

        state.apply_local_action(&HudAction::OpenAnnotate);
        state.apply_update(HudUpdate::EnterAnnotate(HudFrame::live_backdrop(
            state.display_bounds,
        )));
        assert_eq!(state.surface, HudSurfaceMode::Annotate);
        assert_eq!(state.annotation.marks.len(), 1);
    }

    #[test]
    fn late_frame_is_ignored_when_not_capturing() {
        let mut state = HudState::default();
        let original = state.display_bounds;
        state.apply_update(HudUpdate::EnterAnnotate(HudFrame::live_backdrop(
            Rect::new(5, 5, 10, 10),
        )));
        assert_eq!(state.surface, HudSurfaceMode::Dock);
        assert_eq!(state.display_bounds, original);
    }

    #[test]
    fn standalone_controller_opens_annotate_and_answers_in_preview_mode() {
        let mut state = HudState::default();
        StandaloneController.on_action(HudAction::OpenAnnotate, &mut state);
        assert_eq!(state.surface, HudSurfaceMode::Annotate);

        state.surface = HudSurfaceMode::Dock;
        StandaloneController.on_action(
            HudAction::RunTask {
                task: "메일 열어줘".to_string(),
                fast: true,
            },
            &mut state,
        );
        assert_eq!(state.bubble_count(), 1);
        assert!(state.bubbles_unread);
    }

    fn waiting_on_login() -> HudState {
        let mut state = state_with_messages(vec![HudChatMessage::assistant("답장")]);
        state.bubbles_open = true;
        state.apply_local_action(&HudAction::RunTask {
            task: "메일 확인".to_string(),
            fast: true,
        });
        state.apply_update(HudUpdate::SetHandoff(Some(HudHandoff {
            request_id: "human-1".to_string(),
            prompt: "Gmail 로그인을 마쳐 주세요".to_string(),
        })));
        state
    }

    #[test]
    fn a_starting_run_collapses_the_stack_and_later_messages_arrive_unread() {
        let mut state = state_with_messages(vec![HudChatMessage::assistant("답장")]);
        state.bubbles_open = true;
        state.apply_local_action(&HudAction::RunTask {
            task: "메일 확인".to_string(),
            fast: true,
        });
        assert!(!state.bubbles_open);
        assert!(state.run_in_progress);

        state.apply_update(HudUpdate::PushMessage(HudChatMessage::assistant("확인 중")));
        assert!(state.bubbles_unread);

        state.apply_local_action(&HudAction::ToggleBubbles);
        state.apply_update(HudUpdate::SetPhase {
            phase: HudRunPhase::Acting,
            detail: String::new(),
        });
        assert!(state.bubbles_open, "a stack the user reopened stays open");

        state.apply_local_action(&HudAction::ToggleBubbles);
        state.apply_update(HudUpdate::SetPhase {
            phase: HudRunPhase::Done,
            detail: String::new(),
        });
        assert!(
            !state.bubbles_open,
            "the end of a run never forces the stack open"
        );
        assert!(!state.run_in_progress);

        let preview = HudState::from_config(&HudLaunchConfig {
            handoff: Some(HudHandoff {
                request_id: "preview".to_string(),
                prompt: "로그인".to_string(),
            }),
            ..HudLaunchConfig::default()
        });
        assert_eq!(preview.phase, HudRunPhase::NeedsHuman);
        assert!(
            !preview.run_in_progress,
            "previews stay visible to screenshots"
        );
    }

    #[test]
    fn denying_a_confirmation_does_not_end_the_run() {
        let mut state = HudState::default();
        state.apply_update(HudUpdate::SetConfirmation(Some(HudConfirmation {
            id: "cf-1".to_string(),
            title: "확인".to_string(),
            detail: String::new(),
            risk_label: String::new(),
        })));
        state.apply_local_action(&HudAction::Confirm {
            id: "cf-1".to_string(),
            allow: false,
        });
        assert!(state.phase.is_active());
    }

    #[test]
    fn the_handoff_waits_until_answered_stopped_or_the_run_ends() {
        let mut state = waiting_on_login();
        assert_eq!(state.phase, HudRunPhase::NeedsHuman);
        state.apply_update(HudUpdate::PushMessage(HudChatMessage::assistant(
            "기다릴게요",
        )));
        state.apply_local_action(&HudAction::ToggleBubbles);
        assert!(state.handoff.is_some());

        state.apply_local_action(&HudAction::ResumeHumanInput {
            request_id: "human-1".to_string(),
            completed: true,
        });
        assert!(state.handoff.is_none());
        assert_eq!(state.phase, HudRunPhase::Thinking);

        let mut stopped = waiting_on_login();
        stopped.apply_local_action(&HudAction::Stop);
        assert!(stopped.handoff.is_none());

        for phase in [HudRunPhase::Done, HudRunPhase::Error, HudRunPhase::Idle] {
            let mut ended = waiting_on_login();
            ended.apply_update(HudUpdate::SetPhase {
                phase,
                detail: String::new(),
            });
            assert!(ended.handoff.is_none(), "{phase:?}");
        }
    }

    #[test]
    fn setup_never_takes_over_a_running_task() {
        let mut state = HudState::default();
        let snapshot = crate::onboarding::OnboardingSnapshot {
            platform: crate::onboarding::OnboardingPlatform::MacOs,
            items: Vec::new(),
            engines: Vec::new(),
            can_start: true,
            notice: String::new(),
        };
        state.phase = HudRunPhase::Acting;
        state.apply_update(HudUpdate::SetOnboarding(Some(snapshot.clone())));
        assert_eq!(state.surface, HudSurfaceMode::Dock);

        state.phase = HudRunPhase::Done;
        state.apply_update(HudUpdate::SetOnboarding(Some(snapshot)));
        assert_eq!(state.surface, HudSurfaceMode::Onboarding);
    }

    #[test]
    fn command_descriptions_count_private_text_but_never_show_it() {
        use ActionCommand::*;
        const SECRET: &str = "hunter2-비밀";
        let secret = || SECRET.to_string();
        let commands = [
            Type { text: secret() },
            TypeRef {
                target_ref: "@e1".into(),
                text: secret(),
            },
            TypeTarget {
                target: "검색창".into(),
                text: secret(),
            },
            Paste { text: secret() },
            PasteRef {
                target_ref: "@e1".into(),
                text: secret(),
            },
            PasteTarget {
                target: "검색창".into(),
                text: secret(),
            },
        ];
        for command in commands {
            let line = describe_command(&command);
            assert!(!line.contains("hunter2"), "{line}");
            assert!(line.contains("10자"), "{line}");
        }
        for command in [
            Say { text: secret() },
            Note { text: secret() },
            Shell { command: secret() },
            AskUser { prompt: secret() },
            Done { summary: secret() },
            Fail { reason: secret() },
            OpenUrl {
                url: format!("https://me:{SECRET}@mail.example.com/?q={SECRET}"),
            },
            OpenUrl {
                url: format!("data:,{SECRET}"),
            },
            OpenUrl {
                url: format!("mailto:me@example.com?body={SECRET}"),
            },
        ] {
            let line = describe_command(&command);
            assert!(!line.contains("hunter2"), "{line}");
        }
        assert_eq!(
            describe_command(&OpenUrl {
                url: "https://mail.example.com/inbox".into(),
            }),
            "웹 페이지 열기 · mail.example.com"
        );
    }

    #[test]
    fn single_typed_keys_are_hidden_while_shortcuts_are_named() {
        let press = |keys: &[&str]| {
            describe_command(&ActionCommand::Press {
                keys: keys.iter().map(|key| key.to_string()).collect(),
            })
        };
        assert_eq!(press(&["p"]), "키 누르기");
        assert_eq!(press(&["shift", "p"]), "키 누르기");
        assert_eq!(press(&["cmd", "l"]), "cmd+l 누르기");
        assert_eq!(press(&["Enter"]), "Enter 누르기");
    }

    fn status(state: RunState) -> TaskRunStatus {
        serde_json::from_value(serde_json::json!({
            "run_id": "run-1", "state": state, "mode": "drive", "engine": "aether",
            "turn": 1, "commands_executed": 0, "tokens_used": 0, "tokens_saved": 0,
            "summary": "끝났어요",
        }))
        .unwrap()
    }

    fn sync(state: &mut HudState, run: RunState) {
        state.apply_update(HudUpdate::SyncRun(Box::new(HudRunSnapshot {
            run: Some(status(run)),
            ..HudRunSnapshot::default()
        })));
    }

    #[test]
    fn events_during_a_stop_do_not_hide_it_and_a_failure_returns_to_the_latest_phase() {
        let mut state = HudState {
            phase: HudRunPhase::Thinking,
            ..Default::default()
        };
        assert!(state.begin_stop());
        assert!(!state.begin_stop(), "one request at a time");
        state.apply_update(HudUpdate::SetPhase {
            phase: HudRunPhase::Acting,
            detail: String::new(),
        });
        assert_eq!(state.phase, HudRunPhase::Stopping);
        state.apply_update(HudUpdate::StopFailed {
            message: "실패".to_string(),
        });
        assert_eq!(state.phase, HudRunPhase::Acting);

        assert!(state.begin_stop());
        state.apply_update(HudUpdate::StopConfirmed);
        assert_eq!(state.phase, HudRunPhase::Idle);
    }

    #[test]
    fn paused_is_neither_idle_nor_active_and_can_be_resumed() {
        let mut state = HudState::default();
        sync(&mut state, RunState::Paused);
        assert_eq!(state.phase, HudRunPhase::Paused);
        assert!(!state.phase.is_active());
        assert!(!state.run_in_progress);
        state.apply_local_action(&HudAction::ResumeRun);
        assert_eq!(state.phase, HudRunPhase::Thinking);
    }

    #[test]
    fn a_snapshot_restores_a_live_run_and_reports_one_that_ended_meanwhile() {
        let mut state = HudState::default();
        sync(&mut state, RunState::Done);
        assert_eq!(state.phase, HudRunPhase::Idle, "an old run is not news");
        assert!(state.messages.is_empty());

        state.apply_update(HudUpdate::SyncRun(Box::new(HudRunSnapshot {
            run: Some(status(RunState::NeedsConfirmation)),
            confirmation: Some(HudConfirmation {
                id: "cf-1".to_string(),
                title: String::new(),
                detail: String::new(),
                risk_label: String::new(),
            }),
            ..HudRunSnapshot::default()
        })));
        assert_eq!(state.phase, HudRunPhase::Confirming);
        assert!(state.confirmation.is_some());

        sync(&mut state, RunState::Done);
        assert_eq!(state.phase, HudRunPhase::Done);
        assert!(state.confirmation.is_none());
        assert_eq!(state.messages[0].text, "끝났어요");
    }

    #[test]
    fn an_unanswered_handoff_survives_a_core_that_does_not_report_it() {
        let mut state = waiting_on_login();
        sync(&mut state, RunState::NeedsHumanInput);
        assert!(state.handoff.is_some());
        sync(&mut state, RunState::Running);
        assert!(state.handoff.is_none());
        assert_eq!(state.phase, HudRunPhase::Acting);
    }

    #[test]
    fn merging_core_memos_keeps_local_pins_and_remembers_unpinned_ones() {
        let local = HudMemoItem::new(HudMemoKind::Pinned, "내 고정");
        let mut server = HudMemoItem::new(HudMemoKind::Pinned, "서버 고정");
        server.id = "m1".to_string();
        let mut state = HudState {
            memos: vec![local, HudMemoItem::new(HudMemoKind::Steer, "지나간 지시")],
            ..Default::default()
        };
        state.apply_update(HudUpdate::MergeMemos(vec![server.clone()]));
        assert_eq!(bubble_texts(&state), ["내 고정", "서버 고정"]);

        state.apply_local_action(&HudAction::DismissBubble {
            id: "m1".to_string(),
        });
        state.apply_update(HudUpdate::MergeMemos(vec![server]));
        assert_eq!(bubble_texts(&state), ["내 고정"]);
    }

    #[test]
    fn an_empty_annotation_is_never_sent() {
        let mut state = HudState {
            surface: HudSurfaceMode::Annotate,
            ..Default::default()
        };
        state.apply_local_action(&HudAction::SendAnnotation {
            marks: Vec::new(),
            note: " ".to_string(),
        });
        assert_eq!(state.surface, HudSurfaceMode::Annotate);
        assert!(state.messages.is_empty());
        assert_eq!(state.phase, HudRunPhase::Idle);
    }
}
