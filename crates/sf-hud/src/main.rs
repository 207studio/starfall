use anyhow::Result;
use sf_hud::annotate::format_annotation_prompt;
use sf_hud::state::{
    HudAction, HudChatMessage, HudConfirmation, HudController, HudFrame, HudLaunchConfig,
    HudMemoItem, HudMemoKind, HudRunPhase, HudState, HudUpdate,
};
use sf_hud::{HudEventSender, create_hud_window};
use sf_os::{OsBackend, RawFrame};
use sf_overlay::{OverlayHandle, OverlayPhase};
use sf_protocol::{InputMode, Point, Rect, RunState, SessionEvent, StepProfile};
use sf_runtime::server::RunInput;
use sf_runtime::{
    BrainConfig, LocalShellExecutor, MemoEntry, MemoKind, MemoStore, Principal, RuntimeState,
    SkillCache, StarfallBrain,
};
use slint::ComponentHandle;
use std::sync::{Arc, Mutex};

fn local_principal() -> Principal {
    Principal {
        workspace_id: "local".into(),
        subject: "local".into(),
        can_read: true,
        can_write: true,
        can_approve: true,
    }
}

fn to_hud_memo(entry: MemoEntry) -> HudMemoItem {
    let kind = if entry.pinned && entry.kind == MemoKind::Note {
        HudMemoKind::Pinned
    } else {
        match entry.kind {
            MemoKind::Note => HudMemoKind::Note,
            MemoKind::Finding => HudMemoKind::Discovery,
            MemoKind::Steer => HudMemoKind::Steer,
            MemoKind::Annotation => HudMemoKind::Annotation,
        }
    };
    let timestamp = entry
        .source_app
        .unwrap_or_else(|| "저장됨".to_string());
    HudMemoItem {
        id: entry.id,
        kind,
        text: entry.text,
        pinned: entry.pinned,
        timestamp,
    }
}

fn to_runtime_memo_kind(kind: HudMemoKind) -> (MemoKind, bool) {
    match kind {
        HudMemoKind::Pinned => (MemoKind::Note, true),
        HudMemoKind::Discovery => (MemoKind::Finding, false),
        HudMemoKind::Annotation => (MemoKind::Annotation, false),
        HudMemoKind::Steer => (MemoKind::Steer, false),
        HudMemoKind::Note => (MemoKind::Note, false),
    }
}

fn primary_display_rect(backend: &dyn OsBackend) -> Rect {
    backend
        .displays()
        .ok()
        .and_then(|list| list.into_iter().next())
        .map(|d| {
            Rect::new(
                d.origin_x,
                d.origin_y,
                d.width_pt.round().max(1.0) as u32,
                d.height_pt.round().max(1.0) as u32,
            )
        })
        .unwrap_or_else(|| Rect::new(0, 0, 1920, 1080))
}

fn bgra_frame_to_hud_frame(frame: &RawFrame, max_edge: u32) -> HudFrame {
    let d = &frame.display;
    let display = Rect::new(
        d.origin_x,
        d.origin_y,
        d.width_pt.round().max(1.0) as u32,
        d.height_pt.round().max(1.0) as u32,
    );
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;
    if src_w == 0 || src_h == 0 || frame.bytes_per_row < src_w * 4 {
        return HudFrame {
            width: 0,
            height: 0,
            rgba: Vec::new(),
            display,
            pointer_x_norm: 0.25,
        };
    }
    let scale = (frame.width.max(frame.height) as f64 / f64::from(max_edge.max(1))).max(1.0);
    let dst_w = ((src_w as f64) / scale).round().max(1.0) as usize;
    let dst_h = ((src_h as f64) / scale).round().max(1.0) as usize;
    let mut rgba = vec![0u8; dst_w * dst_h * 4];
    for dy in 0..dst_h {
        let sy = ((dy * src_h) / dst_h).min(src_h - 1);
        let row_off = sy * frame.bytes_per_row;
        for dx in 0..dst_w {
            let sx = ((dx * src_w) / dst_w).min(src_w - 1);
            let s = row_off + sx * 4;
            let o = (dy * dst_w + dx) * 4;
            if s + 3 < frame.bgra.len() {
                rgba[o] = frame.bgra[s + 2];
                rgba[o + 1] = frame.bgra[s + 1];
                rgba[o + 2] = frame.bgra[s];
                rgba[o + 3] = 255;
            }
        }
    }
    HudFrame {
        width: dst_w as u32,
        height: dst_h as u32,
        rgba,
        display,
        pointer_x_norm: 0.25,
    }
}

struct LiveHudController {
    rt: tokio::runtime::Runtime,
    backend: Arc<dyn OsBackend>,
    runtime_state: Arc<RuntimeState>,
    memo: MemoStore,
    overlay: OverlayHandle,
    display_rect: Rect,
    sender: Arc<Mutex<Option<HudEventSender>>>,
    active_run_id: Arc<Mutex<Option<String>>>,
}

impl LiveHudController {
    fn new() -> Result<(Arc<Self>, HudLaunchConfig)> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let backend = sf_os::default_backend();
        let display_rect = primary_display_rect(backend.as_ref());
        let memo = match MemoStore::default_path() {
            Some(path) => MemoStore::with_path(path),
            None => MemoStore::new(),
        };
        let overlay = OverlayHandle::spawn();
        let mut brain = StarfallBrain::new(
            Arc::clone(&backend),
            BrainConfig {
                mode: InputMode::Drive,
                ..BrainConfig::default()
            },
        )
        .with_shell_executor(Arc::new(LocalShellExecutor::default()))
        .with_memo_store(memo.clone())
        .with_overlay(overlay.clone());
        if let Some(cache_path) = SkillCache::default_cache_path() {
            brain = brain.with_skill_cache(SkillCache::with_path(cache_path));
        }
        let runtime_state = Arc::new(RuntimeState::new(Arc::new(brain)));
        let initial_memos: Vec<HudMemoItem> = memo.list().into_iter().map(to_hud_memo).collect();
        let config = HudLaunchConfig {
            display_bounds: display_rect,
            initial_memos,
            initial_messages: vec![HudChatMessage::assistant(
                "✦ Starfall 준비 완료 — GUI·CLI·메모·주석까지 한 번에 시켜보세요.",
            )],
            ..HudLaunchConfig::default()
        };
        let controller = Arc::new(Self {
            rt,
            backend,
            runtime_state,
            memo,
            overlay,
            display_rect,
            sender: Arc::new(Mutex::new(None)),
            active_run_id: Arc::new(Mutex::new(None)),
        });
        Ok((controller, config))
    }

    fn attach_sender(self: &Arc<Self>, sender: HudEventSender) {
        *self.sender.lock().unwrap() = Some(sender.clone());
        let mut events = self.runtime_state.brain.subscribe();
        let memo = self.memo.clone();
        let active_run_id = Arc::clone(&self.active_run_id);
        self.rt.spawn(async move {
            while let Ok(ev) = events.recv().await {
                match ev {
                    SessionEvent::CommandPlanned { seq, command } => {
                        let _ = sender.send(HudUpdate::SetPhase {
                            phase: HudRunPhase::Acting,
                            detail: format!("#{seq} {:?}", command),
                        });
                    }
                    SessionEvent::CommandExecuted {
                        seq,
                        ok,
                        via,
                        error,
                        telemetry,
                        ..
                    } => {
                        let status = if ok {
                            via.clone()
                        } else {
                            error.clone().unwrap_or_else(|| "failed".into())
                        };
                        let _ = sender.send(HudUpdate::PushMessage(HudChatMessage::step(
                            format!("#{seq} {}", telemetry.command_verb),
                            if ok {
                                format!("{} 완료", telemetry.command_verb)
                            } else {
                                error.unwrap_or_else(|| "실행 실패".into())
                            },
                            status,
                            ok,
                            !ok,
                        )));
                        let memos = memo.list().into_iter().map(to_hud_memo).collect();
                        let _ = sender.send(HudUpdate::SetMemos(memos));
                    }
                    SessionEvent::Say { text } => {
                        let _ = sender.send(HudUpdate::PushMessage(HudChatMessage::assistant(text)));
                    }
                    SessionEvent::ConfirmationRequired {
                        confirmation_id,
                        command,
                        verdict,
                        ..
                    } => {
                        let _ = sender.send(HudUpdate::SetConfirmation(Some(HudConfirmation {
                            id: confirmation_id,
                            title: format!("{:?}", command),
                            detail: verdict.reason,
                            risk_label: verdict.rule_id,
                        })));
                    }
                    SessionEvent::StatusChanged { status } => {
                        let phase = HudRunPhase::from_run_state(status.state);
                        if matches!(
                            status.state,
                            RunState::Done | RunState::Failed | RunState::Stopped
                        ) {
                            *active_run_id.lock().unwrap() = None;
                            let _ = sender.send(HudUpdate::SetConfirmation(None));
                            let msg = if !status.summary.is_empty() {
                                status.summary.clone()
                            } else if let Some(err) = status.error.clone() {
                                format!("오류: {err}")
                            } else {
                                format!("상태: {:?}", status.state)
                            };
                            let _ = sender.send(HudUpdate::PushMessage(HudChatMessage::assistant(msg)));
                            let memos = memo.list().into_iter().map(to_hud_memo).collect();
                            let _ = sender.send(HudUpdate::SetMemos(memos));
                        }
                        let _ = sender.send(HudUpdate::SetPhase {
                            phase,
                            detail: format!(
                                "{} · turn {} · {} cmds",
                                status.engine, status.turn, status.commands_executed
                            ),
                        });
                    }
                    SessionEvent::Killed { .. } => {
                        *active_run_id.lock().unwrap() = None;
                        let _ = sender.send(HudUpdate::SetPhase {
                            phase: HudRunPhase::Idle,
                            detail: "중지됨".into(),
                        });
                    }
                    _ => {}
                }
            }
        });
    }

    fn resolve_fast_engine(&self, fast: bool) -> (Option<String>, Option<String>) {
        if !fast {
            return (None, None);
        }
        let report = self.runtime_state.brain.doctor_report();
        let aether_ready = report
            .engines
            .iter()
            .any(|e| e.id == "aether" && e.auth_ready);
        if aether_ready {
            (Some("aether".into()), Some("gpt-6-luna".into()))
        } else if report.recommended_engine.as_deref() == Some("codex") {
            (Some("codex".into()), Some("gpt-6.2-sol".into()))
        } else {
            (None, None)
        }
    }

    fn start_task(&self, task: String, fast: bool) {
        let runtime_state = Arc::clone(&self.runtime_state);
        let active_run_id = Arc::clone(&self.active_run_id);
        let sender = self.sender.lock().unwrap().clone();
        let (engine, model) = self.resolve_fast_engine(fast);
        self.rt.spawn(async move {
            let input = RunInput {
                task,
                mode: Some(InputMode::Drive),
                engine,
                model,
                target_app: None,
                max_turns: Some(12),
                max_turns_hard: Some(32),
                max_context_tokens: None,
                stagnation_limit: None,
                resume_run_id: None,
                computer_id: None,
                step_profile: Some(StepProfile::Gui),
            };
            match runtime_state
                .start_run(local_principal(), None, input)
                .await
            {
                Ok(status) => {
                    *active_run_id.lock().unwrap() = Some(status.run_id);
                }
                Err((_, body)) => {
                    if let Some(tx) = sender {
                        let _ = tx.send(HudUpdate::SetPhase {
                            phase: HudRunPhase::Error,
                            detail: body.0.to_string(),
                        });
                        let _ = tx.send(HudUpdate::PushMessage(HudChatMessage::assistant(format!(
                            "실행을 시작하지 못했어요: {}",
                            body.0
                        ))));
                    }
                }
            }
        });
    }
}

impl HudController for LiveHudController {
    fn on_action(&self, action: HudAction, state: &mut HudState) {
        match action {
            HudAction::RunTask { task, fast } => {
                state.apply_local_action(&HudAction::RunTask {
                    task: task.clone(),
                    fast,
                });
                self.start_task(task, fast);
            }
            HudAction::Steer { text } => {
                state.apply_local_action(&HudAction::Steer { text: text.clone() });
                let run_id = self.active_run_id.lock().unwrap().clone();
                if let Some(id) = run_id {
                    self.runtime_state.steer(&id, &text);
                }
                self.memo
                    .add(MemoKind::Steer, &text, false, Some("Starfall HUD"));
                state.memos = self.memo.list().into_iter().map(to_hud_memo).collect();
            }
            HudAction::Stop => {
                state.apply_local_action(&HudAction::Stop);
                let _ = self.runtime_state.brain.stop();
                *self.active_run_id.lock().unwrap() = None;
            }
            HudAction::Confirm { id, allow } => {
                state.apply_local_action(&HudAction::Confirm {
                    id: id.clone(),
                    allow,
                });
                self.runtime_state
                    .confirm_for(&local_principal(), &id, allow);
            }
            HudAction::AddMemo { text, kind } => {
                let (memo_kind, pinned) = to_runtime_memo_kind(kind);
                let _ = self
                    .memo
                    .add(memo_kind, &text, pinned, Some("Starfall HUD"));
                state.memos = self.memo.list().into_iter().map(to_hud_memo).collect();
            }
            HudAction::TogglePinMemo { id } => {
                let _ = self.memo.toggle_pin(&id);
                state.memos = self.memo.list().into_iter().map(to_hud_memo).collect();
            }
            HudAction::DeleteMemo { id } => {
                let _ = self.memo.delete(&id);
                state.memos = self.memo.list().into_iter().map(to_hud_memo).collect();
            }
            HudAction::OpenAnnotate => {
                state.apply_local_action(&HudAction::OpenAnnotate);
                let backend = Arc::clone(&self.backend);
                let sender = self.sender.lock().unwrap().clone();
                std::thread::spawn(move || {
                    if let Ok(raw) = backend.capture_screen(None, &[]) {
                        let hud_frame = bgra_frame_to_hud_frame(&raw, 1600);
                        if let Some(tx) = sender {
                            let _ = tx.send(HudUpdate::EnterAnnotate(hud_frame));
                        }
                    }
                });
            }
            HudAction::SendAnnotation { marks, note } => {
                let prompt = format_annotation_prompt(&marks, &note, state.display_bounds);
                let was_running = state.phase.is_active();
                let fast = state.fast_mode;
                state.apply_local_action(&HudAction::SendAnnotation { marks, note });
                self.memo
                    .add(MemoKind::Annotation, &prompt, false, Some("Annotation"));
                state.memos = self.memo.list().into_iter().map(to_hud_memo).collect();
                if was_running {
                    if let Some(id) = self.active_run_id.lock().unwrap().clone() {
                        self.runtime_state.steer(&id, &prompt);
                    }
                } else {
                    self.start_task(prompt, fast);
                }
            }
            HudAction::ComposerGaze { target } => {
                if !state.phase.is_active() {
                    if let Some(gaze_pt) = target {
                        let bot_pt = Point {
                            x: (gaze_pt.x - 160).max(self.display_rect.x + 60),
                            y: (gaze_pt.y - 70).max(self.display_rect.y + 60),
                        };
                        self.overlay.show_bot(
                            self.display_rect,
                            None,
                            None,
                            Some(bot_pt),
                            false,
                            Some(gaze_pt),
                            OverlayPhase::Observing,
                            "✦ STARFALL · 듣는 중...",
                            0,
                        );
                    } else {
                        self.overlay.hide();
                    }
                }
            }
            HudAction::ToggleTheme => {
                state.apply_local_action(&HudAction::ToggleTheme);
            }
        }
    }
}

#[cfg(unix)]
fn ensure_desktop_path() {
    let mut entries: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|raw| std::env::split_paths(&raw).collect())
        .unwrap_or_default();
    let mut extras = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        extras.push(home.join(".local/bin"));
        extras.push(home.join(".cargo/bin"));
        extras.push(home.join(".npm-global/bin"));
    }
    extras.push(std::path::PathBuf::from("/opt/homebrew/bin"));
    extras.push(std::path::PathBuf::from("/opt/homebrew/sbin"));
    extras.push(std::path::PathBuf::from("/usr/local/bin"));
    let mut changed = false;
    for dir in extras {
        if dir.is_dir() && !entries.contains(&dir) {
            entries.push(dir);
            changed = true;
        }
    }
    if changed && let Ok(joined) = std::env::join_paths(entries) {
        unsafe {
            std::env::set_var("PATH", joined);
        }
    }
}

#[cfg(not(unix))]
fn ensure_desktop_path() {}

fn main() -> Result<()> {
    ensure_desktop_path();
    let (controller, config) = LiveHudController::new()?;
    let (window, sender) = create_hud_window(config, controller.clone())?;
    controller.attach_sender(sender);
    window
        .run()
        .map_err(|err| anyhow::anyhow!("Slint HUD event loop failed: {err}"))
}
