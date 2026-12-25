use crate::annotate::{AnnotationKind, AnnotationMark};
use crate::state::{
    HudChatMessage, HudConfirmation, HudConnection, HudHandoff, HudMemoItem, HudMemoKind,
    HudRunPhase, HudRunSnapshot, HudUpdate, describe_command, run_detail, run_outcome,
};
use anyhow::{Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use sf_protocol::{
    ActionCommand, DoctorReport, InputMode, Rect, RunState, SessionEvent, StepProfile,
    TaskRunStatus,
};
use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::{COOKIE, ORIGIN};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

const POINT_REGION_HALF_PX: i32 = 18;
const POINT_REGION_SIZE_PX: u32 = 36;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const WS_RETRY_MIN: Duration = Duration::from_millis(500);
const WS_RETRY_MAX: Duration = Duration::from_secs(3);
const WS_PING_INTERVAL: Duration = Duration::from_secs(10);
const WS_RECEIVE_DEADLINE: Duration = Duration::from_secs(30);
const UNREADABLE_STATUS: &str = "작업 상태를 해석하지 못했어요";
const DISPLAY_MISMATCH: &str = "session_computer_mismatch";
const SESSION_MISSING: &str = "Starfall session not found";

pub const CORE_PRIMARY_DISPLAY_ID: u32 = 0;

#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CoreAuth {
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
}

impl CoreAuth {
    pub fn from_json_line(line: &str) -> Result<Self> {
        let auth: Self = serde_json::from_str(line.trim())
            .map_err(|_| anyhow::anyhow!("--auth-stdin 입력이 올바른 JSON 한 줄이 아니에요"))?;
        let auth = Self {
            cookie: clean_opt(auth.cookie),
            origin: clean_opt(auth.origin),
        };
        let printable = |value: &Option<String>| {
            value
                .as_deref()
                .is_none_or(|text| text.bytes().all(|b| b == b' ' || b.is_ascii_graphic()))
        };
        if !printable(&auth.cookie) || !printable(&auth.origin) {
            bail!("--auth-stdin 값에 헤더로 보낼 수 없는 문자가 있어요");
        }
        Ok(auth)
    }
}

impl fmt::Debug for CoreAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreAuth")
            .field("cookie", &self.cookie.as_ref().map(|_| "<redacted>"))
            .field("origin", &self.origin)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CoreLinkConfig {
    pub core_url: String,
    pub session_id: Option<String>,
    pub bot_id: Option<String>,
    pub cookie: Option<String>,
    pub origin: String,
}

impl fmt::Debug for CoreLinkConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreLinkConfig")
            .field("core_url", &self.core_url)
            .field("session_id", &self.session_id)
            .field("bot_id", &self.bot_id)
            .field("cookie", &self.cookie.as_ref().map(|_| "<redacted>"))
            .field("origin", &self.origin)
            .finish()
    }
}

impl CoreLinkConfig {
    pub fn new(
        core_url: impl AsRef<str>,
        session_id: Option<String>,
        bot_id: Option<String>,
    ) -> Result<Self> {
        let base = normalize_base_url(core_url.as_ref())?;
        let session_id = clean_opt(session_id);
        let bot_id = clean_opt(bot_id);
        let origin = origin_of(&base);
        Ok(Self {
            core_url: base,
            session_id,
            bot_id,
            cookie: None,
            origin,
        })
    }

    pub fn with_auth(mut self, auth: CoreAuth) -> Self {
        self.cookie = auth.cookie;
        if let Some(origin) = auth.origin {
            self.origin = origin_of(&origin);
        }
        self
    }

    pub fn ws_request(&self) -> Result<Request> {
        let mut request = self.ws_url().into_client_request()?;
        let headers = request.headers_mut();
        headers.insert(ORIGIN, HeaderValue::from_str(&self.origin)?);
        if let Some(cookie) = &self.cookie {
            let mut value = HeaderValue::from_str(cookie)?;
            value.set_sensitive(true);
            headers.insert(COOKIE, value);
        }
        Ok(request)
    }

    pub fn resolved_session_id(&self) -> String {
        if let Some(session) = &self.session_id {
            session.clone()
        } else if let Some(bot) = &self.bot_id {
            format!("bot-{bot}")
        } else {
            "default".to_string()
        }
    }

    pub fn ws_url(&self) -> String {
        let ws_base = if let Some(rest) = self.core_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.core_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            self.core_url.clone()
        };
        if let Some(session) = &self.session_id {
            format!(
                "{ws_base}/v1/starfall/ws?session_id={}",
                encode_component(session)
            )
        } else if let Some(bot) = &self.bot_id {
            format!("{ws_base}/v1/starfall/ws?bot_id={}", encode_component(bot))
        } else {
            format!("{ws_base}/v1/starfall/ws")
        }
    }

    pub fn sessions_url(&self) -> String {
        format!("{}/v1/starfall/sessions", self.core_url)
    }

    pub fn status_url(&self) -> String {
        if let Some(session) = &self.session_id {
            format!(
                "{}/v1/starfall/status?session_id={}",
                self.core_url,
                encode_component(session)
            )
        } else if let Some(bot) = &self.bot_id {
            format!(
                "{}/v1/starfall/status?bot_id={}",
                self.core_url,
                encode_component(bot)
            )
        } else {
            format!("{}/v1/starfall/status", self.core_url)
        }
    }

    pub fn run_url(&self) -> String {
        if let Some(session) = &self.session_id {
            format!(
                "{}/v1/starfall/sessions/{}/run",
                self.core_url,
                encode_component(session)
            )
        } else {
            format!("{}/v1/starfall/run", self.core_url)
        }
    }

    pub fn stop_url(&self) -> String {
        if self.session_id.is_some() || self.bot_id.is_some() {
            format!(
                "{}/v1/starfall/sessions/{}/stop",
                self.core_url,
                encode_component(&self.resolved_session_id())
            )
        } else {
            format!("{}/v1/starfall/stop", self.core_url)
        }
    }

    pub fn confirm_url(&self) -> String {
        if self.session_id.is_some() || self.bot_id.is_some() {
            format!(
                "{}/v1/starfall/sessions/{}/confirm",
                self.core_url,
                encode_component(&self.resolved_session_id())
            )
        } else {
            format!("{}/v1/starfall/confirm", self.core_url)
        }
    }

    pub fn resume_url(&self) -> String {
        if self.session_id.is_some() || self.bot_id.is_some() {
            format!(
                "{}/v1/starfall/sessions/{}/resume",
                self.core_url,
                encode_component(&self.resolved_session_id())
            )
        } else {
            format!("{}/v1/starfall/resume", self.core_url)
        }
    }

    pub fn human_input_url(&self) -> String {
        format!(
            "{}/v1/starfall/sessions/{}/human-input",
            self.core_url,
            encode_component(&self.resolved_session_id())
        )
    }

    pub fn doctor_url(&self) -> String {
        format!("{}/v1/starfall/doctor", self.core_url)
    }

    pub fn memory_url(&self) -> String {
        format!(
            "{}/v1/starfall/sessions/{}/memory",
            self.core_url,
            encode_component(&self.resolved_session_id())
        )
    }
}

pub fn normalize_base_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("--core-url 값이 비어 있어요");
    }
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| {
            anyhow::anyhow!("--core-url은 http:// 또는 https:// 주소여야 해요: {raw}")
        })?;
    if rest.is_empty() || rest.starts_with('/') {
        bail!("--core-url 호스트가 비어 있어요: {raw}");
    }
    Ok(trimmed.to_string())
}

pub fn origin_of(url: &str) -> String {
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return url.trim().to_string();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{scheme}://{host}")
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn marks_to_annotations(marks: &[AnnotationMark], display: Rect) -> (Vec<String>, Vec<Rect>) {
    let mut targets = Vec::new();
    let mut regions = Vec::new();
    for mark in marks {
        let note = mark.note.trim();
        if !note.is_empty() {
            targets.push(note.to_string());
        }
        let rect = mark.to_display_rect(display);
        match mark.kind {
            AnnotationKind::Region => {
                if rect.w > 0 && rect.h > 0 {
                    regions.push(rect);
                }
            }
            AnnotationKind::Point => {
                regions.push(Rect::new(
                    rect.x.saturating_sub(POINT_REGION_HALF_PX),
                    rect.y.saturating_sub(POINT_REGION_HALF_PX),
                    POINT_REGION_SIZE_PX,
                    POINT_REGION_SIZE_PX,
                ));
            }
        }
    }
    (targets, regions)
}

pub fn ends_run(event: &SessionEvent) -> bool {
    match event {
        SessionEvent::StatusChanged { status } => matches!(
            status.state,
            RunState::Done | RunState::Failed | RunState::Stopped
        ),
        SessionEvent::Killed { .. } => true,
        _ => false,
    }
}

pub fn hud_updates(event: SessionEvent) -> Vec<HudUpdate> {
    let ended = ends_run(&event);
    match event {
        SessionEvent::CommandPlanned { seq, command } => vec![HudUpdate::SetPhase {
            phase: HudRunPhase::Acting,
            detail: format!("#{seq} {}", describe_command(&command)),
        }],
        SessionEvent::CommandExecuted {
            seq,
            ok,
            via,
            error,
            telemetry,
            ..
        } => {
            let status = if ok {
                via
            } else {
                error.clone().unwrap_or_else(|| "failed".into())
            };
            vec![HudUpdate::PushMessage(HudChatMessage::step(
                format!("#{seq} {}", telemetry.command_verb),
                if ok {
                    format!("{} 완료", telemetry.command_verb)
                } else {
                    error.unwrap_or_else(|| "실행 실패".into())
                },
                status,
                ok,
                !ok,
            ))]
        }
        SessionEvent::Say { text } => {
            vec![HudUpdate::PushMessage(HudChatMessage::assistant(text))]
        }
        SessionEvent::ConfirmationRequired {
            confirmation_id,
            command,
            verdict,
            ..
        } => {
            let detail = match &command {
                ActionCommand::Shell { command } => format!("{}\n\n{command}", verdict.reason),
                _ => verdict.reason,
            };
            vec![HudUpdate::SetConfirmation(Some(HudConfirmation {
                id: confirmation_id,
                title: describe_command(&command),
                detail,
                risk_label: verdict.rule_id,
            }))]
        }
        SessionEvent::HumanInputRequired {
            request_id, prompt, ..
        } => vec![HudUpdate::SetHandoff(Some(HudHandoff {
            request_id,
            prompt,
        }))],
        SessionEvent::StatusChanged { status } => {
            let mut updates = Vec::new();
            if status.state != RunState::NeedsHumanInput {
                updates.push(HudUpdate::SetHandoff(None));
            }
            updates.push(HudUpdate::SetPhase {
                phase: HudRunPhase::from_run_state(status.state),
                detail: run_detail(&status),
            });
            if status.state != RunState::NeedsConfirmation {
                updates.push(HudUpdate::SetConfirmation(None));
            }
            if ended {
                updates.push(HudUpdate::PushMessage(HudChatMessage::assistant(
                    run_outcome(&status),
                )));
            }
            updates
        }
        SessionEvent::Killed { .. } => vec![
            HudUpdate::SetHandoff(None),
            HudUpdate::SetConfirmation(None),
            HudUpdate::SetPhase {
                phase: HudRunPhase::Idle,
                detail: "중지됨".into(),
            },
        ],
        _ => Vec::new(),
    }
}

pub fn ws_resume_human_input_payload(request_id: &str, completed: bool) -> String {
    json!({
        "event": "resume_human_input",
        "request_id": request_id,
        "completed": completed,
    })
    .to_string()
}

#[derive(Deserialize)]
struct CoreMemo {
    id: String,
    text: String,
    kind: Option<String>,
    author: Option<String>,
    created_at_ms: Option<i64>,
}

impl From<CoreMemo> for HudMemoItem {
    fn from(memo: CoreMemo) -> Self {
        let kind = match memo.kind.as_deref() {
            Some("pinned") => HudMemoKind::Pinned,
            Some("finding") => HudMemoKind::Discovery,
            Some("annotation") => HudMemoKind::Annotation,
            Some("steer") => HudMemoKind::Steer,
            _ => HudMemoKind::Note,
        };
        Self {
            id: memo.id,
            kind,
            text: memo.text,
            pinned: kind == HudMemoKind::Pinned,
            timestamp: memo.author.unwrap_or_else(|| "동기화됨".to_string()),
        }
    }
}

fn memory_entries(body: &Value) -> Option<&Vec<Value>> {
    body.get("memory").and_then(Value::as_array)
}

pub fn parse_memory_items(body: &Value) -> Vec<HudMemoItem> {
    let mut memos: Vec<CoreMemo> = memory_entries(body)
        .into_iter()
        .flatten()
        .filter_map(|entry| CoreMemo::deserialize(entry).ok())
        .collect();
    memos.sort_by_key(|memo| std::cmp::Reverse(memo.created_at_ms.unwrap_or(0)));
    memos.into_iter().map(HudMemoItem::from).collect()
}

pub fn parse_run_snapshot(body: &Value) -> serde_json::Result<HudRunSnapshot> {
    let field = |key: &str| {
        [body.get(key), body.pointer(&format!("/session/{key}"))]
            .into_iter()
            .flatten()
            .find(|value| !value.is_null())
    };
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let confirmation = field("pending_confirmation").and_then(|pending| {
        Some(HudConfirmation {
            id: pending.get("confirmation_id")?.as_str()?.to_string(),
            title: match text(pending, "command") {
                command if command.is_empty() || command.starts_with("open_url") => {
                    "확인이 필요한 작업".to_string()
                }
                command => format!("확인이 필요한 작업 · {command}"),
            },
            detail: text(pending, "reason"),
            risk_label: "재연결 후 복원됨".to_string(),
        })
    });
    let handoff = field("pending_human_input").and_then(|pending| {
        Some(HudHandoff {
            request_id: pending.get("request_id")?.as_str()?.to_string(),
            prompt: text(pending, "prompt"),
        })
    });
    Ok(HudRunSnapshot {
        run: field("run").map(TaskRunStatus::deserialize).transpose()?,
        confirmation,
        handoff,
        handoff_known: body.get("pending_human_input").is_some()
            || body.pointer("/session/pending_human_input").is_some(),
    })
}

pub fn run_id_of(body: &Value) -> Option<String> {
    ["/run_id", "/run/run_id"]
        .iter()
        .find_map(|path| body.pointer(path).and_then(Value::as_str))
        .map(str::to_string)
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoreError {
    pub status: Option<u16>,
    pub code: String,
    pub body: Value,
    context: &'static str,
}

impl CoreError {
    fn new(context: &'static str, code: impl Into<String>) -> Self {
        Self {
            status: None,
            code: code.into(),
            body: Value::Null,
            context,
        }
    }

    pub fn is_unreadable_status(&self) -> bool {
        self.status.is_none() && self.code.starts_with(UNREADABLE_STATUS)
    }

    pub fn needs_auth(&self) -> bool {
        matches!(self.status, Some(401 | 403))
    }

    pub fn is_unsupported(&self) -> bool {
        matches!(self.status, Some(404 | 405 | 501))
    }

    fn is_missing_session(&self) -> bool {
        self.status == Some(404) && self.code == SESSION_MISSING
    }

    fn is_display_mismatch(&self) -> bool {
        self.status == Some(409) && self.code == DISPLAY_MISMATCH
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let context = self.context;
        match self.status {
            Some(401 | 403) => write!(f, "{context}: 인증이 필요하거나 권한이 없어요"),
            Some(status) if self.code.is_empty() => write!(f, "{context}: HTTP {status}"),
            Some(status) => write!(f, "{context}: {} (HTTP {status})", self.code),
            None => write!(f, "{context}: {}", self.code),
        }
    }
}

impl std::error::Error for CoreError {}

type CoreResult<T> = std::result::Result<T, CoreError>;

pub struct RunRequest<'a> {
    pub task: &'a str,
    pub marks: &'a [AnnotationMark],
    pub display: Rect,
    pub annotated: bool,
    pub fast: bool,
    pub engine: Option<String>,
    pub model: Option<String>,
}

fn annotate_payload(payload: &mut Value, marks: &[AnnotationMark], display: Rect, annotated: bool) {
    let (targets, regions) = marks_to_annotations(marks, display);
    payload["annotated_targets"] = json!(targets);
    payload["annotated_regions"] = json!(regions);
    if !annotated {
        return;
    }
    let marks: Vec<Value> = marks
        .iter()
        .map(|mark| {
            let mut mark = json!(mark);
            mark["normalized"] = json!(true);
            mark
        })
        .collect();
    payload["marks"] = json!(marks);
    payload["deliver_to_chat"] = json!(false);
}

struct Route {
    session_id: Option<String>,
    wanted_display: u32,
    bound_display: Option<u32>,
}

#[derive(Clone)]
pub struct CoreClient {
    config: CoreLinkConfig,
    agent: ureq::Agent,
    route: Arc<Mutex<Route>>,
    route_changed: watch::Sender<u64>,
    ping_interval: Duration,
    receive_deadline: Duration,
}

impl CoreClient {
    pub fn new(config: CoreLinkConfig) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(HTTP_TIMEOUT)
            .timeout_read(HTTP_TIMEOUT)
            .timeout_write(HTTP_TIMEOUT)
            .redirects(0)
            .build();
        Self {
            config,
            agent,
            route: Arc::new(Mutex::new(Route {
                session_id: None,
                wanted_display: CORE_PRIMARY_DISPLAY_ID,
                bound_display: None,
            })),
            route_changed: watch::Sender::new(0),
            ping_interval: WS_PING_INTERVAL,
            receive_deadline: WS_RECEIVE_DEADLINE,
        }
    }

    pub fn on_display(self, display_id: u32) -> Self {
        self.route().wanted_display = display_id;
        self
    }

    fn route(&self) -> MutexGuard<'_, Route> {
        self.route.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn link(&self) -> CoreLinkConfig {
        let mut link = self.config.clone();
        if let Some(session) = &self.route().session_id {
            link.session_id = Some(session.clone());
        }
        link
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<Value>,
        context: &'static str,
    ) -> CoreResult<Value> {
        let mut request = self
            .agent
            .request(method, url)
            .set("Origin", &self.config.origin);
        if let Some(cookie) = &self.config.cookie {
            request = request.set("Cookie", cookie);
        }
        let sent = match body {
            Some(body) => request.send_json(body),
            None => request.call(),
        };
        match sent {
            Ok(response) if response.status() < 300 => response
                .into_json::<Value>()
                .map_err(|_| CoreError::new(context, "응답을 읽지 못했어요")),
            Ok(response) | Err(ureq::Error::Status(_, response)) => {
                let status = response.status();
                let body = response.into_json::<Value>().unwrap_or(Value::Null);
                let code = body
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                Err(CoreError {
                    status: Some(status),
                    code,
                    body,
                    context,
                })
            }
            Err(ureq::Error::Transport(failure)) => Err(CoreError::new(
                context,
                format!("Core에 연결하지 못했어요 ({})", failure.kind()),
            )),
        }
    }

    fn post(&self, url: &str, body: Value, context: &'static str) -> CoreResult<Value> {
        self.request("POST", url, Some(body), context)
    }

    fn accepted(&self, url: &str, body: Value, context: &'static str) -> CoreResult<()> {
        let answer = self.post(url, body, context)?;
        if answer.get("ok").and_then(Value::as_bool) == Some(false) {
            return Err(CoreError::new(context, "Core가 요청을 받아들이지 않았어요"));
        }
        Ok(())
    }

    fn create_session(&self, id: &str, display_id: u32) -> CoreResult<()> {
        self.post(
            &self.config.sessions_url(),
            json!({
                "id": id,
                "bot_id": self.config.bot_id,
                "mode": InputMode::Drive,
                "display_id": display_id,
            }),
            "Core 세션 준비 실패",
        )
        .map(|_| ())
    }

    fn has_named_session(&self) -> bool {
        let link = self.link();
        link.session_id.is_some() || link.bot_id.is_some()
    }

    pub fn ensure_session(&self) -> CoreResult<()> {
        if !self.has_named_session() {
            return Ok(());
        }
        let wanted = self.route().wanted_display;
        let bound = match self.create_session(&self.link().resolved_session_id(), wanted) {
            Ok(()) => wanted,
            Err(err) if err.is_display_mismatch() => err
                .body
                .get("display_id")
                .and_then(Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
                .unwrap_or(wanted),
            Err(err) => return Err(err),
        };
        self.route().bound_display = Some(bound);
        Ok(())
    }

    pub fn target_display(&self, display_id: u32) -> CoreResult<()> {
        {
            let mut route = self.route();
            route.wanted_display = display_id;
            if route.bound_display == Some(display_id) {
                return Ok(());
            }
        }
        let named = self.config.session_id.is_some() || self.config.bot_id.is_some();
        let base = self.config.resolved_session_id();
        let scoped = format!("{base}-display-{display_id}");
        let session_id = if named {
            match self.create_session(&base, display_id) {
                Ok(()) => None,
                Err(err) if err.is_display_mismatch() => {
                    self.create_session(&scoped, display_id)?;
                    Some(scoped)
                }
                Err(err) => return Err(err),
            }
        } else if display_id == CORE_PRIMARY_DISPLAY_ID {
            None
        } else {
            self.create_session(&scoped, display_id)?;
            Some(scoped)
        };
        let moved = {
            let mut route = self.route();
            route.bound_display = Some(display_id);
            std::mem::replace(&mut route.session_id, session_id.clone()) != session_id
        };
        if moved {
            self.route_changed.send_modify(|version| *version += 1);
        }
        Ok(())
    }

    pub fn fetch_status(&self) -> CoreResult<Value> {
        self.request(
            "GET",
            &self.link().status_url(),
            None,
            "Core 상태 조회 실패",
        )
    }

    pub fn fetch_snapshot(&self) -> CoreResult<HudRunSnapshot> {
        self.fetch_status().and_then(|body| {
            parse_run_snapshot(&body).map_err(|err| {
                CoreError::new(
                    "Core 상태 조회 실패",
                    format!("{UNREADABLE_STATUS} ({err})"),
                )
            })
        })
    }

    pub fn fetch_doctor(&self) -> CoreResult<DoctorReport> {
        const CONTEXT: &str = "Core 엔진 조회 실패";
        let body = self.request("GET", &self.config.doctor_url(), None, CONTEXT)?;
        serde_json::from_value(body).map_err(|_| CoreError::new(CONTEXT, "응답 형식이 달라요"))
    }

    pub fn fetch_memory(&self) -> CoreResult<Vec<HudMemoItem>> {
        const CONTEXT: &str = "Core 메모 조회 실패";
        let body = self.request("GET", &self.link().memory_url(), None, CONTEXT)?;
        if memory_entries(&body).is_none() {
            return Err(CoreError::new(CONTEXT, "응답에 메모 목록이 없어요"));
        }
        Ok(parse_memory_items(&body))
    }

    pub fn run_task(&self, request: &RunRequest<'_>) -> CoreResult<Value> {
        let mut payload = json!({
            "task": request.task,
            "mode": InputMode::Drive,
            "step_profile": StepProfile::Gui,
            "max_turns": 12,
            "max_turns_hard": 32,
            "fast": request.fast,
        });
        annotate_payload(
            &mut payload,
            request.marks,
            request.display,
            request.annotated,
        );
        if let Some(engine) = &request.engine {
            payload["engine"] = json!(engine);
        }
        if let Some(model) = &request.model {
            payload["model"] = json!(model);
        }
        self.submit_run(payload, "Core 실행 요청 실패")
    }

    pub fn steer(
        &self,
        run_id: &str,
        text: &str,
        marks: &[AnnotationMark],
        display: Rect,
        annotated: bool,
    ) -> CoreResult<Value> {
        let mut payload = json!({
            "run_id": run_id,
            "task": text,
        });
        annotate_payload(&mut payload, marks, display, annotated);
        self.submit_run(payload, "Core 추가 지시 실패")
    }

    fn submit_run(&self, mut payload: Value, context: &'static str) -> CoreResult<Value> {
        if let Some(bot_id) = &self.config.bot_id {
            payload["bot_id"] = json!(bot_id);
        }
        match self.post(&self.link().run_url(), payload.clone(), context) {
            Err(err) if err.is_missing_session() && payload.get("run_id").is_none() => {
                self.ensure_session()?;
                self.post(&self.link().run_url(), payload, context)
            }
            sent => sent,
        }
    }

    pub fn stop(&self) -> CoreResult<bool> {
        const CONTEXT: &str = "Core 중지 요청 실패";
        let body = self.post(&self.link().stop_url(), json!({}), CONTEXT)?;
        body.get("stopped")
            .and_then(Value::as_bool)
            .ok_or_else(|| CoreError::new(CONTEXT, "중지됐는지 확인하지 못했어요"))
    }

    pub fn resume(&self, run_id: Option<&str>) -> CoreResult<Value> {
        let body = match run_id {
            Some(run_id) => json!({ "run_id": run_id }),
            None => json!({}),
        };
        self.post(&self.link().resume_url(), body, "Core 이어서 하기 실패")
    }

    pub fn confirm(&self, confirmation_id: &str, allow: bool) -> CoreResult<()> {
        self.accepted(
            &self.link().confirm_url(),
            json!({
                "confirmation_id": confirmation_id,
                "allow": allow,
            }),
            "Core 승인 응답 실패",
        )
    }

    pub fn resume_human_input(&self, request_id: &str, completed: bool) -> CoreResult<()> {
        self.accepted(
            &self.link().human_input_url(),
            json!({
                "request_id": request_id,
                "completed": completed,
            }),
            "Core 직접 입력 응답 실패",
        )
    }

    pub fn add_memory(&self, kind: &str, text: &str) -> CoreResult<HudMemoItem> {
        const CONTEXT: &str = "Core 메모 저장 실패";
        let body = self.post(
            &self.link().memory_url(),
            json!({
                "kind": kind,
                "text": text,
            }),
            CONTEXT,
        )?;
        body.get("entry")
            .and_then(|entry| CoreMemo::deserialize(entry).ok())
            .map(HudMemoItem::from)
            .ok_or_else(|| CoreError::new(CONTEXT, "저장된 메모를 확인하지 못했어요"))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CoreLinkEvent {
    Connection(HudConnection),
    Snapshot(HudRunSnapshot),
    Session(SessionEvent),
    Rejected(String),
    Unreadable(String),
}

fn parse_ws_message(text: &str) -> serde_json::Result<CoreLinkEvent> {
    let body: Value = serde_json::from_str(text)?;
    if body.get("event").and_then(Value::as_str) == Some("rejected") {
        let reason = body
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Ok(CoreLinkEvent::Rejected(reason.to_string()));
    }
    serde_json::from_value(body).map(CoreLinkEvent::Session)
}

async fn refresh_snapshot(client: &CoreClient, on_event: &mut impl FnMut(CoreLinkEvent)) {
    match blocking(client, CoreClient::fetch_snapshot).await {
        Ok(snapshot) => on_event(CoreLinkEvent::Snapshot(snapshot)),
        Err(err) if err.is_unreadable_status() => {
            on_event(CoreLinkEvent::Unreadable(err.to_string()));
        }
        Err(_) => {}
    }
}

fn failed_connection(err: &WsError) -> Option<HudConnection> {
    match err {
        WsError::Http(response) if matches!(response.status().as_u16(), 401 | 403) => {
            Some(HudConnection::AuthRequired)
        }
        _ => None,
    }
}

async fn blocking<T: Send + 'static>(
    client: &CoreClient,
    call: impl FnOnce(&CoreClient) -> CoreResult<T> + Send + 'static,
) -> CoreResult<T> {
    let client = client.clone();
    tokio::task::spawn_blocking(move || call(&client))
        .await
        .unwrap_or_else(|_| Err(CoreError::new("Core 요청 실패", "작업이 중단됐어요")))
}

pub async fn run_ws_loop(
    client: CoreClient,
    mut commands: UnboundedReceiver<String>,
    mut on_event: impl FnMut(CoreLinkEvent),
) {
    let mut route_changed = client.route_changed.subscribe();
    let mut unsent: VecDeque<String> = VecDeque::new();
    let mut backoff = WS_RETRY_MIN;
    let mut shown = HudConnection::Connecting;
    let mut ever_connected = false;
    on_event(CoreLinkEvent::Connection(shown));
    loop {
        route_changed.mark_unchanged();
        let mut failure = HudConnection::Connecting;
        let mut moved = false;
        let opened = match blocking(&client, CoreClient::ensure_session).await {
            Ok(()) => match client.link().ws_request() {
                Ok(request) => {
                    let connecting = tokio_tungstenite::connect_async(request);
                    match tokio::time::timeout(HTTP_TIMEOUT, connecting).await {
                        Ok(Ok((socket, _))) => Some(socket),
                        Ok(Err(err)) => {
                            failure = failed_connection(&err).unwrap_or(failure);
                            None
                        }
                        Err(_) => None,
                    }
                }
                Err(_) => None,
            },
            Err(err) => {
                if err.needs_auth() {
                    failure = HudConnection::AuthRequired;
                }
                None
            }
        };
        if let Some(socket) = opened {
            backoff = WS_RETRY_MIN;
            ever_connected = true;
            shown = HudConnection::Connected;
            on_event(CoreLinkEvent::Connection(shown));
            refresh_snapshot(&client, &mut on_event).await;
            let (mut write, mut read) = socket.split();
            let mut ping = tokio::time::interval_at(
                Instant::now() + client.ping_interval,
                client.ping_interval,
            );
            ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let silence = tokio::time::sleep(client.receive_deadline);
            tokio::pin!(silence);
            'connected: loop {
                while let Some(payload) = unsent.pop_front() {
                    if write
                        .send(Message::Text(payload.clone().into()))
                        .await
                        .is_err()
                    {
                        unsent.push_front(payload);
                        break 'connected;
                    }
                }
                tokio::select! {
                    incoming = read.next() => {
                        match incoming {
                            Some(Ok(Message::Text(text))) => match parse_ws_message(text.as_str()) {
                                Ok(event) => on_event(event),
                                Err(err) => {
                                    on_event(CoreLinkEvent::Unreadable(format!(
                                        "Core 이벤트를 해석하지 못했어요 ({err})"
                                    )));
                                    refresh_snapshot(&client, &mut on_event).await;
                                }
                            },
                            Some(Ok(Message::Ping(payload))) => {
                                if write.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                            _ => {}
                        }
                        silence.as_mut().reset(Instant::now() + client.receive_deadline);
                    }
                    _ = ping.tick() => {
                        if write.send(Message::Ping(Vec::new().into())).await.is_err() {
                            break;
                        }
                    }
                    () = &mut silence => break,
                    outbound = commands.recv() => match outbound {
                        Some(payload) => unsent.push_back(payload),
                        None => return,
                    },
                    Ok(()) = route_changed.changed() => {
                        moved = true;
                        break;
                    }
                }
            }
        }
        if failure == HudConnection::Connecting && ever_connected {
            failure = HudConnection::Reconnecting;
        }
        if shown != failure {
            shown = failure;
            on_event(CoreLinkEvent::Connection(shown));
        }
        if moved {
            continue;
        }
        let retry = tokio::time::sleep(backoff);
        tokio::pin!(retry);
        loop {
            tokio::select! {
                _ = &mut retry => break,
                Ok(()) = route_changed.changed() => break,
                outbound = commands.recv() => match outbound {
                    Some(payload) => unsent.push_back(payload),
                    None => return,
                },
            }
        }
        backoff = (backoff * 2).min(WS_RETRY_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener as AsyncTcpListener;

    #[test]
    fn core_link_urls_and_ws_scheme_are_normalized() {
        let cfg =
            CoreLinkConfig::new("http://127.0.0.1:4207/", None, Some("bot_kiwi".into())).unwrap();
        assert_eq!(cfg.core_url, "http://127.0.0.1:4207");
        assert_eq!(cfg.resolved_session_id(), "bot-bot_kiwi");
        assert_eq!(
            cfg.ws_url(),
            "ws://127.0.0.1:4207/v1/starfall/ws?bot_id=bot_kiwi"
        );
        assert_eq!(cfg.run_url(), "http://127.0.0.1:4207/v1/starfall/run");
        assert_eq!(
            cfg.stop_url(),
            "http://127.0.0.1:4207/v1/starfall/sessions/bot-bot_kiwi/stop"
        );
        assert_eq!(
            cfg.confirm_url(),
            "http://127.0.0.1:4207/v1/starfall/sessions/bot-bot_kiwi/confirm"
        );

        let scoped = CoreLinkConfig::new(
            "https://constellation.207studio.dev///",
            Some("sess/1".into()),
            None,
        )
        .unwrap();
        assert_eq!(
            scoped.ws_url(),
            "wss://constellation.207studio.dev/v1/starfall/ws?session_id=sess%2F1"
        );
        assert_eq!(
            scoped.run_url(),
            "https://constellation.207studio.dev/v1/starfall/sessions/sess%2F1/run"
        );
        assert!(CoreLinkConfig::new("ftp://example.com", None, None).is_err());
        assert!(CoreLinkConfig::new("", None, None).is_err());
    }

    #[test]
    fn marks_convert_to_annotated_targets_and_regions_for_zero_double_confirm() {
        let display = Rect::new(0, 0, 1000, 500);
        let marks = vec![
            AnnotationMark::region(1, 0.1, 0.2, 0.3, 0.4, "배포 시작"),
            AnnotationMark::point(2, 0.5, 0.5, "  "),
        ];
        let (targets, regions) = marks_to_annotations(&marks, display);
        assert_eq!(targets, vec!["배포 시작"]);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0], Rect::new(100, 100, 300, 200));
        assert_eq!(regions[1], Rect::new(482, 232, 36, 36));
    }

    #[test]
    fn auth_is_read_from_json_and_never_printed() {
        let auth = CoreAuth::from_json_line("{\"cookie\":\"byeolchae=s3cret\",\"origin\":\"\"}\n")
            .unwrap();
        assert_eq!(auth.cookie.as_deref(), Some("byeolchae=s3cret"));
        assert!(auth.origin.is_none());

        let cfg = CoreLinkConfig::new("http://127.0.0.1:4207/base", None, None)
            .unwrap()
            .with_auth(auth.clone());
        assert_eq!(cfg.origin, "http://127.0.0.1:4207");
        assert!(!format!("{auth:?} {cfg:?}").contains("s3cret"));

        let explicit = CoreAuth::from_json_line(r#"{"origin":"https://core.example/x"}"#).unwrap();
        assert_eq!(cfg.with_auth(explicit).origin, "https://core.example");

        for bad in [
            "",
            "s3cret",
            r#"{"cookie":5}"#,
            r#"{"cookie":"a\r\nHost: x"}"#,
        ] {
            let err = CoreAuth::from_json_line(bad).unwrap_err().to_string();
            assert!(!err.contains("s3cret"), "{err}");
        }
    }

    #[test]
    fn core_memory_is_read_from_memory_author_and_finding_newest_first() {
        let items = parse_memory_items(&json!({"memory": [
            {"id": "a", "author": "키위", "kind": "finding", "text": "먼저", "created_at_ms": 1},
            {"id": "b", "author": "owner", "kind": "pinned", "text": "나중", "created_at_ms": 2},
        ]}));
        assert_eq!(
            items
                .iter()
                .map(|m| (m.id.as_str(), m.kind, m.timestamp.as_str(), m.pinned))
                .collect::<Vec<_>>(),
            [
                ("b", HudMemoKind::Pinned, "owner", true),
                ("a", HudMemoKind::Discovery, "키위", false),
            ]
        );
    }

    fn run_json(state: &str) -> Value {
        json!({
            "run_id": "run-1", "state": state, "mode": "drive", "engine": "aether",
            "turn": 2, "commands_executed": 3, "tokens_used": 0, "tokens_saved": 0,
            "summary": "",
        })
    }

    #[test]
    fn the_status_snapshot_carries_run_confirmation_and_handoff() {
        let parsed = |body: Value| parse_run_snapshot(&body).unwrap();
        let live = parsed(json!({
            "run": run_json("needs_confirmation"),
            "pending_confirmation": {
                "confirmation_id": "cf-1", "command": "click \"삭제\"", "reason": "되돌릴 수 없어요",
            },
        }));
        assert!(live.is_live());
        assert_eq!(live.controllable_run_id().as_deref(), Some("run-1"));
        assert_eq!(live.confirmation.unwrap().id, "cf-1");
        assert!(!live.handoff_known);

        let waiting = parsed(json!({
            "run": run_json("needs_human_input"),
            "pending_confirmation": null,
            "session": {"pending_human_input": {
                "request_id": "human-1", "run_id": "run-1", "prompt": "로그인",
            }},
        }));
        assert_eq!(waiting.handoff.unwrap().request_id, "human-1");

        let paused = parsed(json!({"run": run_json("paused")}));
        assert!(!paused.is_live());
        assert_eq!(paused.controllable_run_id().as_deref(), Some("run-1"));

        let done = parsed(json!({"run": run_json("done")}));
        assert!(done.controllable_run_id().is_none());
    }

    #[test]
    fn a_resolved_confirmation_clears_the_card_without_leaving_the_run() {
        let status = serde_json::from_value(run_json("running")).unwrap();
        let updates = hud_updates(SessionEvent::StatusChanged { status });
        let mut state = crate::state::HudState::default();
        state.apply_update(HudUpdate::SetConfirmation(Some(HudConfirmation {
            id: "cf-1".into(),
            title: String::new(),
            detail: String::new(),
            risk_label: String::new(),
        })));
        for update in updates {
            state.apply_update(update);
        }
        assert!(state.confirmation.is_none());
        assert_eq!(state.phase, HudRunPhase::Acting);
    }

    #[derive(Debug, Clone)]
    struct Call {
        line: String,
        head: String,
        body: Value,
    }

    impl Call {
        fn header(&self, name: &str) -> Option<&str> {
            self.head.lines().find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
            })
        }
    }

    type Calls = Arc<Mutex<Vec<Call>>>;

    fn serve(answer: impl Fn(&Call) -> (u16, Value) + Send + 'static) -> (String, Calls) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let calls = Calls::default();
        let seen = Arc::clone(&calls);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let call = read_call(&mut stream);
                let (status, body) = answer(&call);
                seen.lock().unwrap().push(call);
                let _ = stream.write_all(&http_answer(status, &body));
            }
        });
        (url, calls)
    }

    fn read_call(stream: &mut impl Read) -> Call {
        let mut raw = Vec::new();
        let mut byte = [0u8; 1];
        while !raw.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).unwrap_or(0) == 0 {
                break;
            }
            raw.push(byte[0]);
        }
        let text = String::from_utf8_lossy(&raw).to_string();
        let (line, head) = text.split_once("\r\n").unwrap_or((&text, ""));
        let mut call = Call {
            line: line.trim_end_matches(" HTTP/1.1").to_string(),
            head: head.to_string(),
            body: Value::Null,
        };
        let length = call
            .header("content-length")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body).unwrap();
        call.body = serde_json::from_slice(&body).unwrap_or(Value::Null);
        call
    }

    fn http_answer(status: u16, body: &Value) -> Vec<u8> {
        let body = body.to_string();
        format!(
            "HTTP/1.1 {status} Status\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    fn signed_in(url: &str, session: Option<&str>) -> CoreClient {
        CoreClient::new(
            CoreLinkConfig::new(url, session.map(str::to_string), Some("kiwi".into()))
                .unwrap()
                .with_auth(CoreAuth {
                    cookie: Some("byeolchae=token".into()),
                    origin: None,
                }),
        )
    }

    fn request<'a>(task: &'a str, marks: &'a [AnnotationMark]) -> RunRequest<'a> {
        RunRequest {
            task,
            marks,
            display: Rect::new(0, 0, 1000, 1000),
            annotated: !marks.is_empty(),
            fast: true,
            engine: Some("aether".into()),
            model: None,
        }
    }

    #[test]
    fn every_http_call_carries_the_cookie_and_origin() {
        let (url, calls) = serve(|_| {
            (
                200,
                json!({
                    "ok": true, "stopped": true, "memory": [],
                    "entry": {"id": "m1", "text": "t", "kind": "pinned", "author": "owner"},
                }),
            )
        });
        let client = signed_in(&url, Some("hud-1"));
        client.ensure_session().unwrap();
        client.fetch_status().unwrap();
        client.fetch_memory().unwrap();
        client.run_task(&request("열어 줘", &[])).unwrap();
        client.confirm("cf-1", true).unwrap();
        client.resume_human_input("human-1", true).unwrap();
        client.resume(Some("run-1")).unwrap();
        assert_eq!(client.add_memory("pinned", "t").unwrap().id, "m1");
        assert!(client.stop().unwrap());
        let _ = client.fetch_doctor();

        let calls = calls.lock().unwrap();
        let lines: Vec<&str> = calls.iter().map(|call| call.line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "POST /v1/starfall/sessions",
                "GET /v1/starfall/status?session_id=hud-1",
                "GET /v1/starfall/sessions/hud-1/memory",
                "POST /v1/starfall/sessions/hud-1/run",
                "POST /v1/starfall/sessions/hud-1/confirm",
                "POST /v1/starfall/sessions/hud-1/human-input",
                "POST /v1/starfall/sessions/hud-1/resume",
                "POST /v1/starfall/sessions/hud-1/memory",
                "POST /v1/starfall/sessions/hud-1/stop",
                "GET /v1/starfall/doctor",
            ]
        );
        for call in calls.iter() {
            assert_eq!(call.header("cookie"), Some("byeolchae=token"), "{call:?}");
            assert_eq!(call.header("origin"), Some(url.as_str()), "{call:?}");
        }
    }

    #[test]
    fn an_annotation_and_a_steer_each_travel_in_one_request() {
        let (url, calls) = serve(|_| (200, json!({"run_id": "run-1"})));
        let client = signed_in(&url, None);
        let marks = [AnnotationMark::region(1, 0.2, 0.2, 0.2, 0.2, "저장 버튼")];
        client.run_task(&request("저장 눌러 줘", &marks)).unwrap();
        client
            .steer("run-1", "거기 말고", &[], Rect::new(0, 0, 10, 10), false)
            .unwrap();

        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        let run = &calls[0].body;
        assert_eq!(run["annotated_targets"], json!(["저장 버튼"]));
        assert_eq!(
            run["annotated_regions"],
            json!([{"x": 200, "y": 200, "w": 200, "h": 200}])
        );
        assert_eq!(run["marks"].as_array().unwrap().len(), 1);
        assert_eq!(run["marks"][0]["normalized"], true);
        assert_eq!(run["deliver_to_chat"], false);
        assert_eq!(run["fast"], true);
        assert_eq!(run["engine"], "aether");
        assert_eq!(calls[1].body["run_id"], "run-1");
        assert!(calls[1].body.get("deliver_to_chat").is_none());
    }

    #[test]
    fn a_stop_is_only_believed_when_core_says_so() {
        let (url, _) = serve(|_| (200, json!({"ok": true})));
        assert!(signed_in(&url, None).stop().is_err());
        let (url, _) = serve(|_| (200, json!({"ok": true, "stopped": false})));
        assert!(!signed_in(&url, None).stop().unwrap());
        let (url, _) = serve(|_| (403, json!({"error": "no"})));
        assert!(signed_in(&url, None).stop().unwrap_err().needs_auth());
    }

    #[test]
    fn another_monitor_gets_a_session_bound_to_that_display() {
        let (url, calls) = serve(|call| {
            if call.body["id"] == "bot-kiwi" && call.body["display_id"] != 0 {
                (
                    409,
                    json!({"error": "session_computer_mismatch", "display_id": 0}),
                )
            } else {
                (200, json!({"session": {}}))
            }
        });
        let client = signed_in(&url, None);
        client.ensure_session().unwrap();
        client.target_display(0).unwrap();
        assert_eq!(calls.lock().unwrap().len(), 1);

        client.target_display(7).unwrap();
        assert_eq!(client.link().resolved_session_id(), "bot-kiwi-display-7");
        let last = calls.lock().unwrap().last().unwrap().body.clone();
        assert_eq!(last["display_id"], 7);
        assert_eq!(last["bot_id"], "kiwi");

        client.target_display(0).unwrap();
        assert_eq!(client.link().resolved_session_id(), "bot-kiwi");
    }

    async fn peek_line(stream: &tokio::net::TcpStream) -> String {
        let mut head = [0u8; 512];
        loop {
            let read = stream.peek(&mut head).await.unwrap();
            let text = String::from_utf8_lossy(&head[..read]);
            if let Some((line, _)) = text.split_once("\r\n") {
                return line.to_string();
            }
            tokio::task::yield_now().await;
        }
    }

    async fn is_websocket(stream: &tokio::net::TcpStream) -> bool {
        peek_line(stream).await.contains("/v1/starfall/ws")
    }

    async fn answer_http(stream: tokio::net::TcpStream, status: u16, body: Value) {
        let mut stream = stream.into_std().unwrap();
        stream.set_nonblocking(false).unwrap();
        tokio::task::spawn_blocking(move || {
            read_call(&mut stream);
            stream.write_all(&http_answer(status, &body)).unwrap();
        })
        .await
        .unwrap();
    }

    async fn next_event(
        events: &mut UnboundedReceiver<CoreLinkEvent>,
        wanted: impl Fn(&CoreLinkEvent) -> bool,
    ) -> Vec<CoreLinkEvent> {
        let mut seen = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = events.recv().await.expect("the link stays alive");
                let found = wanted(&event);
                seen.push(event);
                if found {
                    return;
                }
            }
        })
        .await
        .expect("the event arrives");
        seen
    }

    fn connected(event: &CoreLinkEvent) -> bool {
        *event == CoreLinkEvent::Connection(HudConnection::Connected)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_session_is_prepared_again_and_queued_commands_survive_the_wait() {
        use tokio_tungstenite::tungstenite::handshake::server::{
            ErrorResponse, Request as Handshake, Response,
        };
        let listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (saw_missing, missing) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let mut saw_missing = Some(saw_missing);
            let mut lines = Vec::new();
            let mut headers = None;
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let line = peek_line(&stream).await;
                lines.push(line.clone());
                if !line.contains("/v1/starfall/ws") {
                    let body = json!({"session": {}, "run": run_json("paused")});
                    answer_http(stream, 200, body).await;
                } else if let Some(saw_missing) = saw_missing.take() {
                    answer_http(stream, 404, json!({"error": SESSION_MISSING})).await;
                    saw_missing.send(()).unwrap();
                } else {
                    #[allow(clippy::result_large_err)]
                    let keep =
                        |request: &Handshake,
                         response: Response|
                         -> std::result::Result<Response, ErrorResponse> {
                            let read = |name| {
                                let value = request.headers().get(name)?;
                                Some(value.to_str().unwrap().to_string())
                            };
                            headers = Some((read(COOKIE), read(ORIGIN)));
                            Ok(response)
                        };
                    let mut ws = tokio_tungstenite::accept_hdr_async(stream, keep)
                        .await
                        .unwrap();
                    let status = loop {
                        tokio::select! {
                            message = ws.next() => {
                                let text = message.unwrap().unwrap().into_text().unwrap();
                                break text.to_string();
                            }
                            Ok((stream, _)) = listener.accept() => {
                                lines.push(peek_line(&stream).await);
                                answer_http(stream, 200, json!({"run": run_json("paused")})).await;
                            }
                        }
                    };
                    for text in [
                        json!({"event": "rejected", "reason": "Permission denied"}).to_string(),
                        serde_json::to_string(&SessionEvent::Say {
                            text: "안녕".into(),
                        })
                        .unwrap(),
                    ] {
                        ws.send(Message::Text(text.into())).await.unwrap();
                    }
                    return (status, headers.unwrap(), lines);
                }
            }
        });

        let client = signed_in(&url, Some("hud-1"));
        let (commands, incoming) = tokio::sync::mpsc::unbounded_channel();
        let (seen, mut events) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(run_ws_loop(client, incoming, move |event| {
            let _ = seen.send(event);
        }));
        missing.await.unwrap();
        commands
            .send(ws_resume_human_input_payload("human-9", true))
            .unwrap();

        let before = next_event(&mut events, connected).await;
        assert_eq!(
            before[0],
            CoreLinkEvent::Connection(HudConnection::Connecting)
        );
        let after = next_event(&mut events, |event| {
            matches!(event, CoreLinkEvent::Session(SessionEvent::Say { .. }))
        })
        .await;
        assert!(matches!(&after[0], CoreLinkEvent::Snapshot(snapshot)
            if snapshot.run.as_ref().unwrap().state == RunState::Paused));
        assert!(after.contains(&CoreLinkEvent::Rejected("Permission denied".into())));

        let (delivered, headers, lines) = server.await.unwrap();
        let delivered: Value = serde_json::from_str(&delivered).unwrap();
        assert_eq!(delivered["event"], "resume_human_input");
        assert_eq!(delivered["request_id"], "human-9");
        assert_eq!(headers, (Some("byeolchae=token".into()), Some(url)));
        let prepared = lines
            .iter()
            .filter(|line| line.starts_with("POST /v1/starfall/sessions "))
            .count();
        assert_eq!(prepared, 2, "{lines:?}");
        next_event(&mut events, |event| {
            *event == CoreLinkEvent::Connection(HudConnection::Reconnecting)
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_session_asks_for_auth_and_never_claims_to_be_connected() {
        let (url, _) = serve(|_| (403, json!({"error": "forbidden"})));
        let (_commands, incoming) = tokio::sync::mpsc::unbounded_channel();
        let (seen, mut events) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(run_ws_loop(signed_in(&url, None), incoming, move |event| {
            let _ = seen.send(event);
        }));
        let shown = next_event(&mut events, |event| {
            *event == CoreLinkEvent::Connection(HudConnection::AuthRequired)
        })
        .await;
        assert!(!shown.iter().any(connected));
    }

    #[test]
    fn only_a_null_or_absent_run_means_there_is_no_run() {
        for body in [json!({}), json!({"run": null})] {
            assert!(parse_run_snapshot(&body).unwrap().run.is_none(), "{body}");
        }
        let mut unknown = run_json("running");
        unknown["mode"] = json!("guide");
        assert!(parse_run_snapshot(&json!({"run": unknown})).is_err());

        let (url, _) = serve(move |_| (200, json!({"run": unknown.clone()})));
        let failed = signed_in(&url, None).fetch_snapshot().unwrap_err();
        assert!(failed.is_unreadable_status(), "{failed}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unreadable_event_is_reported_and_the_status_is_read_again() {
        let listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    if is_websocket(&stream).await {
                        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                        socket
                            .send(Message::Text(r#"{"event":"from_the_future"}"#.into()))
                            .await
                            .unwrap();
                        while socket.next().await.is_some() {}
                    } else {
                        answer_http(stream, 200, json!({"run": null})).await;
                    }
                });
            }
        });
        let client = CoreClient::new(CoreLinkConfig::new(url, None, None).unwrap());
        let (_commands, incoming) = tokio::sync::mpsc::unbounded_channel();
        let (seen, mut events) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(run_ws_loop(client, incoming, move |event| {
            let _ = seen.send(event);
        }));
        next_event(&mut events, |event| {
            matches!(event, CoreLinkEvent::Unreadable(_))
        })
        .await;
        next_event(&mut events, |event| {
            matches!(event, CoreLinkEvent::Snapshot(_))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_socket_is_given_up_on_and_reconnected() {
        let listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                if is_websocket(&stream).await {
                    held.push(tokio_tungstenite::accept_async(stream).await.unwrap());
                } else {
                    answer_http(stream, 200, json!({})).await;
                }
            }
        });
        let mut client = CoreClient::new(CoreLinkConfig::new(url, None, None).unwrap());
        client.ping_interval = Duration::from_millis(50);
        client.receive_deadline = Duration::from_millis(200);
        let (_commands, incoming) = tokio::sync::mpsc::unbounded_channel();
        let (seen, mut events) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(run_ws_loop(client, incoming, move |event| {
            let _ = seen.send(event);
        }));
        next_event(&mut events, |event| {
            *event == CoreLinkEvent::Connection(HudConnection::Reconnecting)
        })
        .await;
        next_event(&mut events, connected).await;
    }
}
