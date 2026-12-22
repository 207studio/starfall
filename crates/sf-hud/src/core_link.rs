use crate::annotate::{AnnotationKind, AnnotationMark};
use crate::state::{
    HudChatMessage, HudConfirmation, HudHandoff, HudMemoItem, HudMemoKind, HudRunPhase, HudUpdate,
    describe_command,
};
use crate::HudEventSender;
use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sf_protocol::{ActionCommand, InputMode, Rect, RunState, SessionEvent, StepProfile};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::tungstenite::Message;

const POINT_REGION_HALF_PX: i32 = 18;
const POINT_REGION_SIZE_PX: u32 = 36;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const WS_RETRY_MIN: Duration = Duration::from_millis(500);
const WS_RETRY_MAX: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreLinkConfig {
    pub core_url: String,
    pub session_id: Option<String>,
    pub bot_id: Option<String>,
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
        Ok(Self {
            core_url: base,
            session_id,
            bot_id,
        })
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

    pub fn annotate_url(&self) -> String {
        format!(
            "{}/v1/starfall/sessions/{}/annotate",
            self.core_url,
            encode_component(&self.resolved_session_id())
        )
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
        .ok_or_else(|| anyhow::anyhow!("--core-url은 http:// 또는 https:// 주소여야 해요: {raw}"))?;
    if rest.is_empty() || rest.starts_with('/') {
        bail!("--core-url 호스트가 비어 있어요: {raw}");
    }
    Ok(trimmed.to_string())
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
            if ended {
                updates.push(HudUpdate::SetConfirmation(None));
                let message = if !status.summary.is_empty() {
                    status.summary.clone()
                } else if let Some(err) = &status.error {
                    format!("오류: {err}")
                } else {
                    format!("상태: {:?}", status.state)
                };
                updates.push(HudUpdate::PushMessage(HudChatMessage::assistant(message)));
            }
            updates.push(HudUpdate::SetPhase {
                phase: HudRunPhase::from_run_state(status.state),
                detail: format!(
                    "{} · turn {} · {} cmds",
                    status.engine, status.turn, status.commands_executed
                ),
            });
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

pub fn ws_confirm_payload(confirmation_id: &str, allow: bool) -> String {
    json!({
        "event": "confirm",
        "confirmation_id": confirmation_id,
        "allow": allow,
    })
    .to_string()
}

pub fn ws_resume_human_input_payload(request_id: &str, completed: bool) -> String {
    json!({
        "event": "resume_human_input",
        "request_id": request_id,
        "completed": completed,
    })
    .to_string()
}

pub fn parse_memory_items(body: &Value) -> Vec<HudMemoItem> {
    body.get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry.get("id")?.as_str()?.to_string();
            let text = entry.get("text")?.as_str()?.to_string();
            let kind_raw = entry.get("kind").and_then(Value::as_str).unwrap_or("note");
            let kind = match kind_raw {
                "pinned" => HudMemoKind::Pinned,
                "finding" | "discovery" => HudMemoKind::Discovery,
                "annotation" => HudMemoKind::Annotation,
                "steer" => HudMemoKind::Steer,
                _ => HudMemoKind::Note,
            };
            let timestamp = entry
                .get("actor")
                .and_then(Value::as_str)
                .unwrap_or("동기화됨")
                .to_string();
            Some(HudMemoItem {
                id,
                kind,
                text,
                pinned: matches!(kind, HudMemoKind::Pinned),
                timestamp,
            })
        })
        .collect()
}

#[derive(Clone)]
pub struct CoreClient {
    config: CoreLinkConfig,
    agent: ureq::Agent,
}

impl CoreClient {
    pub fn new(config: CoreLinkConfig) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(HTTP_TIMEOUT)
            .timeout_read(HTTP_TIMEOUT)
            .timeout_write(HTTP_TIMEOUT)
            .build();
        Self { config, agent }
    }

    pub fn config(&self) -> &CoreLinkConfig {
        &self.config
    }

    pub fn ensure_session(&self) -> Result<()> {
        if self.config.session_id.is_none() && self.config.bot_id.is_none() {
            return Ok(());
        }
        let body = json!({
            "id": self.config.resolved_session_id(),
            "bot_id": self.config.bot_id,
            "mode": InputMode::Drive,
        });
        match self.agent.post(&self.config.sessions_url()).send_json(body) {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(409, _)) => Ok(()),
            Err(err) => Err(anyhow::anyhow!("Core 세션 준비 실패: {err}")),
        }
    }

    pub fn fetch_status(&self) -> Result<Value> {
        let resp = self
            .agent
            .get(&self.config.status_url())
            .call()
            .context("Core 상태 조회 실패")?;
        resp.into_json::<Value>()
            .context("Core 상태 JSON 파싱 실패")
    }

    pub fn fetch_memory(&self) -> Result<Vec<HudMemoItem>> {
        let resp = self
            .agent
            .get(&self.config.memory_url())
            .call()
            .context("Core 메모 조회 실패")?;
        let val = resp
            .into_json::<Value>()
            .context("Core 메모 JSON 파싱 실패")?;
        Ok(parse_memory_items(&val))
    }

    pub fn run_task(
        &self,
        task: &str,
        marks: &[AnnotationMark],
        display: Rect,
    ) -> Result<Value> {
        let (targets, regions) = marks_to_annotations(marks, display);
        let mut payload = json!({
            "task": task,
            "mode": InputMode::Drive,
            "step_profile": StepProfile::Gui,
            "max_turns": 12,
            "max_turns_hard": 32,
            "annotated_targets": targets,
            "annotated_regions": regions,
        });
        if let Some(bot_id) = &self.config.bot_id {
            payload["bot_id"] = json!(bot_id);
        }
        let resp = self
            .agent
            .post(&self.config.run_url())
            .send_json(payload)
            .map_err(|err| anyhow::anyhow!("Core 실행 요청 실패: {err}"))?;
        resp.into_json::<Value>()
            .context("Core 실행 응답 파싱 실패")
    }

    pub fn stop(&self) -> Result<()> {
        self.agent
            .post(&self.config.stop_url())
            .send_json(json!({}))
            .map_err(|err| anyhow::anyhow!("Core 중지 요청 실패: {err}"))?;
        Ok(())
    }

    pub fn confirm(&self, confirmation_id: &str, allow: bool) -> Result<()> {
        self.agent
            .post(&self.config.confirm_url())
            .send_json(json!({
                "confirmation_id": confirmation_id,
                "allow": allow,
            }))
            .map_err(|err| anyhow::anyhow!("Core 승인 응답 실패: {err}"))?;
        Ok(())
    }

    pub fn annotate(&self, note: &str) -> Result<()> {
        self.agent
            .post(&self.config.annotate_url())
            .send_json(json!({ "note": note }))
            .map_err(|err| anyhow::anyhow!("Core 주석 전달 실패: {err}"))?;
        Ok(())
    }

    pub fn add_memory(&self, kind: &str, text: &str) -> Result<()> {
        self.agent
            .post(&self.config.memory_url())
            .send_json(json!({
                "kind": kind,
                "text": text,
            }))
            .map_err(|err| anyhow::anyhow!("Core 메모 저장 실패: {err}"))?;
        Ok(())
    }
}

pub async fn run_ws_loop(
    config: CoreLinkConfig,
    mut cmd_rx: UnboundedReceiver<String>,
    mut on_event: impl FnMut(SessionEvent),
) {
    let url = config.ws_url();
    let mut backoff = WS_RETRY_MIN;
    loop {
        match tokio_tungstenite::connect_async(&url).await {
            Ok((socket, _)) => {
                backoff = WS_RETRY_MIN;
                let (mut write, mut read) = socket.split();
                loop {
                    tokio::select! {
                        incoming = read.next() => {
                            match incoming {
                                Some(Ok(Message::Text(text))) => {
                                    if let Ok(event) = serde_json::from_str::<SessionEvent>(text.as_str()) {
                                        on_event(event);
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    if write.send(Message::Pong(payload)).await.is_err() {
                                        break;
                                    }
                                }
                                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                                _ => {}
                            }
                        }
                        outbound = cmd_rx.recv() => {
                            match outbound {
                                Some(payload) => {
                                    if write.send(Message::Text(payload.into())).await.is_err() {
                                        break;
                                    }
                                }
                                None => return,
                            }
                        }
                    }
                }
            }
            Err(_) => {}
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            outbound = cmd_rx.recv() => {
                if outbound.is_none() {
                    return;
                }
            }
        }
        backoff = (backoff * 2).min(WS_RETRY_MAX);
    }
}

pub fn spawn_ws_bridge(
    rt: &tokio::runtime::Runtime,
    client: CoreClient,
    sender: HudEventSender,
    cmd_rx: UnboundedReceiver<String>,
) {
    let config = client.config().clone();
    rt.spawn(async move {
        let ensure_client = client.clone();
        let _ = tokio::task::spawn_blocking(move || ensure_client.ensure_session()).await;
        run_ws_loop(config, cmd_rx, move |event| {
            let ended = ends_run(&event);
            let changes_memos = ended || matches!(event, SessionEvent::CommandExecuted { .. });
            for update in hud_updates(event) {
                let _ = sender.send(update);
            }
            if changes_memos {
                let mem_client = client.clone();
                let mem_sender = sender.clone();
                tokio::task::spawn_blocking(move || {
                    if let Ok(memos) = mem_client.fetch_memory() {
                        let _ = mem_sender.send(HudUpdate::SetMemos(memos));
                    }
                });
            }
        })
        .await;
    });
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
        let cfg = CoreLinkConfig::new(
            "http://127.0.0.1:4207/",
            None,
            Some("bot_kiwi".into()),
        )
        .unwrap();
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
    fn core_client_posts_annotations_and_controls_to_core_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let captured_srv = Arc::clone(&captured);

        let server = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            for _ in 0..3 {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first_line = String::new();
                reader.read_line(&mut first_line).unwrap();
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line == "\n" || line.is_empty() {
                        break;
                    }
                    if let Some((name, val)) = line.split_once(':')
                        && name.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_len = val.trim().parse().unwrap_or(0);
                    }
                }
                let mut body_bytes = vec![0u8; content_len];
                if content_len > 0 {
                    reader.read_exact(&mut body_bytes).unwrap();
                }
                let body = String::from_utf8_lossy(&body_bytes).to_string();
                captured_srv
                    .lock()
                    .unwrap()
                    .push((first_line.trim_end().to_string(), body));
                let mut writer = stream;
                let response = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}";
                writer.write_all(response.as_bytes()).unwrap();
                writer.flush().unwrap();
            }
        });

        let cfg = CoreLinkConfig::new(
            format!("http://{addr}"),
            Some("hud-1".into()),
            Some("kiwi".into()),
        )
        .unwrap();
        let client = CoreClient::new(cfg);
        let marks = vec![AnnotationMark::region(1, 0.2, 0.2, 0.2, 0.2, "저장 버튼")];
        client
            .run_task("저장 눌러 줘", &marks, Rect::new(0, 0, 1000, 1000))
            .unwrap();
        client.confirm("cf-1", true).unwrap();
        client.stop().unwrap();
        server.join().unwrap();

        let calls = captured.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert!(calls[0].0.starts_with("POST /v1/starfall/sessions/hud-1/run "));
        let run_body: Value = serde_json::from_str(&calls[0].1).unwrap();
        assert_eq!(run_body["task"], "저장 눌러 줘");
        assert_eq!(run_body["annotated_targets"], json!(["저장 버튼"]));
        assert_eq!(
            run_body["annotated_regions"],
            json!([{"x": 200, "y": 200, "w": 200, "h": 200}])
        );
        assert!(calls[1].0.starts_with("POST /v1/starfall/sessions/hud-1/confirm "));
        assert!(calls[2].0.starts_with("POST /v1/starfall/sessions/hud-1/stop "));
    }

    #[tokio::test]
    async fn ws_bridge_streams_session_events_and_forwards_client_commands() {
        let listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let say = serde_json::to_string(&SessionEvent::Say {
                text: "Core에서 연결됨".into(),
            })
            .unwrap();
            ws.send(Message::Text(say.into())).await.unwrap();
            let client_msg = ws.next().await.unwrap().unwrap();
            match client_msg {
                Message::Text(text) => text.to_string(),
                other => panic!("unexpected ws message: {other:?}"),
            }
        });

        let cfg = CoreLinkConfig::new(format!("http://{addr}"), None, Some("kiwi".into())).unwrap();
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (evt_tx, mut evt_rx) = tokio::sync::mpsc::unbounded_channel();
        let bridge = tokio::spawn(async move {
            run_ws_loop(cfg, cmd_rx, move |event| {
                let _ = evt_tx.send(event);
            })
            .await;
        });

        let received = tokio::time::timeout(Duration::from_secs(3), evt_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(received, SessionEvent::Say { ref text } if text == "Core에서 연결됨"));

        cmd_tx
            .send(ws_resume_human_input_payload("human-9", true))
            .unwrap();
        let echoed = tokio::time::timeout(Duration::from_secs(3), server_task)
            .await
            .unwrap()
            .unwrap();
        let parsed: Value = serde_json::from_str(&echoed).unwrap();
        assert_eq!(parsed["event"], "resume_human_input");
        assert_eq!(parsed["request_id"], "human-9");
        assert_eq!(parsed["completed"], true);

        drop(cmd_tx);
        let _ = tokio::time::timeout(Duration::from_secs(2), bridge).await;
    }
}
