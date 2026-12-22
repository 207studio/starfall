#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use anyhow::{Result, bail};
use sf_hud::annotate::{AnnotationMark, format_annotation_prompt};
use sf_hud::bubbles::{PinRequest, pin_request};
use sf_hud::core_link::{
    CoreClient, CoreLinkConfig, ends_run, hud_updates, marks_to_annotations, spawn_ws_bridge,
    ws_confirm_payload, ws_resume_human_input_payload,
};
use sf_hud::native;
use sf_hud::onboarding::{
    self, ActivationOutcome, OnboardingAction, OnboardingRecord,
    OnboardingSnapshot, PERMISSION_POLL_INTERVAL,
};
use sf_hud::state::{
    HudAction, HudChatMessage, HudController, HudFrame, HudHandoff, HudLaunchConfig, HudMemoItem,
    HudMemoKind, HudRunPhase, HudState, HudUpdate, StandaloneController,
};
use sf_hud::{HudEventSender, HudShield, create_hud_window, run_hud};
use sf_os::{CapabilityProbe, OsBackend, RawFrame, WindowInfo};
use sf_overlay::{OverlayHandle, OverlayPhase};
use sf_protocol::{
    ActionCommand, DisplayInfo, DoctorReport, EngineStatus, EngineTransport, InputMode,
    PermissionState, Point, Rect, SessionEvent, StepProfile,
};
use sf_runtime::server::RunInput;
use sf_runtime::{
    BrainConfig, LocalShellExecutor, MemoEntry, MemoKind, MemoStore, Principal, RuntimeState,
    SkillCache, StarfallBrain,
};
use slint::ComponentHandle;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

const FROZEN_FRAME_MAX_EDGE: u32 = 8192;
const VEIL_BEFORE_CAPTURE: Duration = Duration::from_millis(120);
const HELP: &str = "starfall-hud — Starfall 데스크톱 HUD

  --core-url <URL>       Constellation Core 서버에 직접 연결해요 (단일 TCC·세션 공유)
  --session <ID>         연결할 Constellation Starfall 세션 ID를 지정해요
  --bot <ID>             연결할 봇 ID를 지정해요 (bot-<ID> 세션 공유)
  --onboarding           설정 카드를 열면서 시작해요
  --preview-onboarding   예시 데이터로 설정 카드만 보여줘요 (에이전트를 실행하지 않아요)
  --preview-handoff      예시 데이터로 직접 입력 말풍선만 보여줘요 (에이전트를 실행하지 않아요)
  --help                 이 도움말을 보여줘요";

#[derive(Debug, Default, PartialEq, Eq)]
struct Flags {
    core_url: Option<String>,
    session: Option<String>,
    bot: Option<String>,
    onboarding: bool,
    preview_onboarding: bool,
    preview_handoff: bool,
    help: bool,
}

impl Flags {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut flags = Self::default();
        let mut iter = args.into_iter();
        while let Some(arg) = iter.next() {
            if let Some(val) = arg.strip_prefix("--core-url=") {
                flags.core_url = Some(val.to_string());
            } else if let Some(val) = arg.strip_prefix("--session=") {
                flags.session = Some(val.to_string());
            } else if let Some(val) = arg.strip_prefix("--bot=") {
                flags.bot = Some(val.to_string());
            } else {
                match arg.as_str() {
                    "--core-url" => {
                        let val = iter
                            .next()
                            .ok_or_else(|| anyhow::anyhow!("--core-url 뒤에 주소가 필요해요\n\n{HELP}"))?;
                        flags.core_url = Some(val);
                    }
                    "--session" => {
                        let val = iter
                            .next()
                            .ok_or_else(|| anyhow::anyhow!("--session 뒤에 세션 ID가 필요해요\n\n{HELP}"))?;
                        flags.session = Some(val);
                    }
                    "--bot" => {
                        let val = iter
                            .next()
                            .ok_or_else(|| anyhow::anyhow!("--bot 뒤에 봇 ID가 필요해요\n\n{HELP}"))?;
                        flags.bot = Some(val);
                    }
                    "--onboarding" => flags.onboarding = true,
                    "--preview-onboarding" => flags.preview_onboarding = true,
                    "--preview-handoff" => flags.preview_handoff = true,
                    "--help" | "-h" => flags.help = true,
                    _ => bail!("알 수 없는 옵션이에요: {arg}\n\n{HELP}"),
                }
            }
        }
        Ok(flags)
    }

    fn is_preview(&self) -> bool {
        self.preview_onboarding || self.preview_handoff
    }
}

#[derive(Default)]
struct Setup {
    record: OnboardingRecord,
    record_path: Option<PathBuf>,
    notice: String,
    session: u64,
    wake: Option<mpsc::Sender<()>>,
}

impl Setup {
    fn load(record_path: Option<PathBuf>) -> Self {
        Self {
            record: record_path
                .as_deref()
                .map(onboarding::load_record)
                .unwrap_or_default(),
            record_path,
            ..Self::default()
        }
    }

    fn snapshot(&self, report: &DoctorReport, probes: &[CapabilityProbe]) -> OnboardingSnapshot {
        let mut snapshot =
            onboarding::snapshot(report, probes, self.record.preferred_engine.as_deref());
        if !self.notice.is_empty() {
            snapshot.notice = self.notice.clone();
        }
        snapshot
    }

    fn begin(&mut self) -> (u64, mpsc::Receiver<()>) {
        let (wake, woken) = mpsc::channel();
        self.session += 1;
        self.notice.clear();
        self.wake = Some(wake);
        (self.session, woken)
    }

    fn is_open(&self) -> bool {
        self.wake.is_some()
    }

    fn refresh(&self) {
        if let Some(wake) = &self.wake {
            let _ = wake.send(());
        }
    }

    fn report(&mut self, notice: impl Into<String>) {
        self.notice = notice.into();
        self.refresh();
    }

    fn close(&mut self, skipped: bool) -> Result<()> {
        self.session += 1;
        self.wake = None;
        self.record.skipped = skipped;
        self.record.completed |= !skipped;
        match self.record_path.as_deref() {
            Some(path) => onboarding::save_record(path, &self.record),
            None => Ok(()),
        }
    }
}

fn lock_setup(setup: &Mutex<Setup>) -> MutexGuard<'_, Setup> {
    setup.lock().expect("setup state poisoned")
}

fn watch_setup(
    woken: mpsc::Receiver<()>,
    interval: Duration,
    mut probe: impl FnMut() -> OnboardingSnapshot,
    mut publish: impl FnMut(OnboardingSnapshot),
) {
    let mut published = None;
    loop {
        let snapshot = probe();
        if published.as_ref() != Some(&snapshot) {
            publish(snapshot.clone());
            published = Some(snapshot);
        }
        if woken.recv_timeout(interval) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
}

fn choose_engine(
    report: &DoctorReport,
    preferred: Option<&str>,
    fast: bool,
) -> (Option<String>, Option<String>) {
    let ready = |id: &str| {
        report
            .engines
            .iter()
            .any(|engine| engine.id == id && engine.installed && engine.auth_ready)
    };
    let automatic = || {
        if !fast {
            None
        } else if ready("aether") {
            Some("aether")
        } else {
            report
                .recommended_engine
                .as_deref()
                .filter(|id| *id == "codex")
        }
    };
    let engine = preferred.filter(|id| ready(id)).or_else(automatic);
    let model = match engine {
        Some("aether") if fast => Some("gpt-6-luna"),
        Some("codex") if fast => Some("gpt-6.2-sol"),
        _ => None,
    };
    (engine.map(str::to_string), model.map(str::to_string))
}

fn answer_handoff(state: &mut HudState, action: &HudAction, accepted: bool) -> bool {
    let HudAction::ResumeHumanInput { completed, .. } = action else {
        return false;
    };
    if accepted {
        state.apply_local_action(action);
    } else if *completed {
        state.handoff_notice = "이어서 진행하지 못했어요. 이미 끝난 요청일 수 있어요.".to_string();
    }
    !accepted && !*completed
}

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
    let timestamp = entry.source_app.unwrap_or_else(|| "저장됨".to_string());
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

fn display_rect(display: &DisplayInfo) -> Rect {
    Rect::new(
        display.origin_x,
        display.origin_y,
        display.width_pt.round().max(1.0) as u32,
        display.height_pt.round().max(1.0) as u32,
    )
}

fn capture_display(backend: &dyn OsBackend, target: Rect) -> Result<HudFrame> {
    let display_id = backend
        .displays()?
        .iter()
        .find(|display| display_rect(display) == target)
        .map(|display| display.id);
    let raw = backend.capture_screen(display_id, &[])?;
    Ok(bgra_frame_to_hud_frame(&raw, FROZEN_FRAME_MAX_EDGE))
}

fn app_behind_the_bar(windows: &[WindowInfo]) -> Option<&WindowInfo> {
    windows.iter().find(|w| {
        !w.is_own
            && w.layer == 0
            && w.bounds.area() > 0
            && !w.owner_name.is_empty()
            && !w.owner_name.to_ascii_lowercase().starts_with("starfall")
    })
}

fn hand_keyboard_back(backend: &dyn OsBackend) {
    let windows = backend.windows(None).unwrap_or_default();
    if let Some(behind) = app_behind_the_bar(&windows) {
        let app = behind.pid.to_string();
        let _ = backend.execute(
            &ActionCommand::FocusApp { app },
            InputMode::Drive,
            None,
            None,
        );
    }
}

fn live_backdrop_notice(err: &anyhow::Error) -> String {
    if err.to_string().contains("permission") {
        "화면 기록 권한이 없어 실시간 화면 위에서 주석을 열었어요. 시스템 설정 › 개인정보 보호 및 보안 › 화면 기록에서 Starfall을 켜면 화면이 고정돼요.".to_string()
    } else {
        format!("화면을 고정하지 못해 실시간 화면 위에서 주석을 열었어요: {err}")
    }
}

fn bgra_frame_to_hud_frame(frame: &RawFrame, max_edge: u32) -> HudFrame {
    let display = display_rect(&frame.display);
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;
    if src_w == 0 || src_h == 0 || frame.bytes_per_row < src_w * 4 {
        return HudFrame::live_backdrop(display);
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
    sender: Arc<Mutex<Option<HudEventSender>>>,
    active_run_id: Arc<Mutex<Option<String>>>,
    setup: Arc<Mutex<Setup>>,
    shield: Arc<HudShield>,
}

impl LiveHudController {
    fn new(force_setup: bool) -> Result<(Arc<Self>, HudLaunchConfig)> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let backend = sf_os::default_backend();
        let (display_bounds, displays) = display_layout(backend.as_ref());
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
        let shield = Arc::new(HudShield::default());
        brain = brain.with_dispatch_shield(shield.clone());
        if let Some(cache_path) = SkillCache::default_cache_path() {
            brain = brain.with_skill_cache(SkillCache::with_path(cache_path));
        }
        let runtime_state = Arc::new(RuntimeState::new(Arc::new(brain)));
        let setup = Setup::load(onboarding::default_record_path());
        let snapshot = setup.snapshot(
            &runtime_state.brain.doctor_report(),
            &backend.capability_probes(),
        );
        let onboarding =
            onboarding::should_open(&setup.record, &snapshot, force_setup).then_some(snapshot);
        let initial_memos: Vec<HudMemoItem> = memo.list().into_iter().map(to_hud_memo).collect();
        let config = HudLaunchConfig {
            display_bounds,
            displays,
            initial_memos,
            initial_messages: vec![HudChatMessage::assistant(
                "Starfall 준비 완료 — GUI·CLI·메모·주석까지 한 번에 시켜보세요.",
            )],
            onboarding,
            ..HudLaunchConfig::default()
        };
        let controller = Arc::new(Self {
            rt,
            backend,
            runtime_state,
            memo,
            overlay,
            sender: Arc::new(Mutex::new(None)),
            active_run_id: Arc::new(Mutex::new(None)),
            setup: Arc::new(Mutex::new(setup)),
            shield,
        });
        Ok((controller, config))
    }

    fn attach_sender(self: &Arc<Self>, sender: HudEventSender) {
        *self.sender.lock().unwrap() = Some(sender.clone());
        self.shield.attach(sender.clone());
        let mut events = self.runtime_state.brain.subscribe();
        let memo = self.memo.clone();
        let active_run_id = Arc::clone(&self.active_run_id);
        self.rt.spawn(async move {
            loop {
                let event = match events.recv().await {
                    Ok(event) => event,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                };
                let ended = ends_run(&event);
                let changes_memos = ended || matches!(event, SessionEvent::CommandExecuted { .. });
                if ended {
                    *active_run_id.lock().unwrap() = None;
                }
                for update in hud_updates(event) {
                    let _ = sender.send(update);
                }
                if changes_memos {
                    let memos = memo.list().into_iter().map(to_hud_memo).collect();
                    let _ = sender.send(HudUpdate::SetMemos(memos));
                }
            }
        });
    }

    fn open_setup(&self) {
        let Some(sender) = self.sender.lock().unwrap().clone() else {
            return;
        };
        let (session, woken) = lock_setup(&self.setup).begin();
        let setup = Arc::clone(&self.setup);
        let brain = Arc::clone(&self.runtime_state.brain);
        let backend = Arc::clone(&self.backend);
        std::thread::spawn(move || {
            watch_setup(
                woken,
                PERMISSION_POLL_INTERVAL,
                || {
                    let report = brain.doctor_report();
                    let probes = backend.capability_probes();
                    lock_setup(&setup).snapshot(&report, &probes)
                },
                |snapshot| {
                    let setup = Arc::clone(&setup);
                    let _ = sender.send_if(
                        move || lock_setup(&setup).session == session,
                        HudUpdate::SetOnboarding(Some(snapshot)),
                    );
                },
            );
        });
    }

    fn run_setup_task(&self, task: impl FnOnce(&HudEventSender) -> String + Send + 'static) {
        let Some(sender) = self.sender.lock().unwrap().clone() else {
            return;
        };
        let setup = Arc::clone(&self.setup);
        std::thread::spawn(move || {
            let notice = task(&sender);
            lock_setup(&setup).report(notice);
        });
    }

    fn setup_step(&self, step: OnboardingAction, state: &mut HudState) {
        match step {
            OnboardingAction::ActivateItem { id } => {
                let Some(snapshot) = state.onboarding.clone() else {
                    return;
                };
                self.run_setup_task(move |sender| {
                    match onboarding::activate_item(&snapshot, &id) {
                        Ok(ActivationOutcome::OpenedSettings) => {
                            let _ = sender.step_aside();
                            String::new()
                        }
                        Ok(ActivationOutcome::CopyToClipboard(text)) => {
                            let _ = sender.copy_text(text);
                            "명령어를 복사했어요. 터미널에 붙여 넣고 실행해 주세요.".to_string()
                        }
                        Ok(ActivationOutcome::Nothing) => String::new(),
                        Err(err) => format!("열지 못했어요: {err}"),
                    }
                });
            }
            OnboardingAction::ConnectEngine { id } => {
                self.run_setup_task(move |sender| match onboarding::connect_engine(&id) {
                    Ok(()) => {
                        let _ = sender.step_aside();
                        "로그인을 마치면 자동으로 확인할게요.".to_string()
                    }
                    Err(err) => format!("연결을 시작하지 못했어요: {err}"),
                });
            }
            OnboardingAction::SelectEngine { id } => {
                let mut setup = lock_setup(&self.setup);
                setup.record.preferred_engine = Some(id);
                setup.report(String::new());
            }
            OnboardingAction::Recheck => lock_setup(&self.setup).report(String::new()),
            OnboardingAction::Finish | OnboardingAction::Skip => {
                let saved = lock_setup(&self.setup).close(step == OnboardingAction::Skip);
                state.apply_update(HudUpdate::SetOnboarding(None));
                if let Err(err) = saved {
                    state.apply_update(HudUpdate::PushMessage(HudChatMessage::assistant(format!(
                        "설정을 저장하지 못했어요: {err}"
                    ))));
                }
            }
        }
    }

    fn reload_memos(&self, state: &mut HudState) {
        state.memos = self.memo.list().into_iter().map(to_hud_memo).collect();
        state.close_stack_if_empty();
    }

    fn start_task(&self, task: String, fast: bool, marks: Vec<AnnotationMark>, display: Rect) {
        let runtime_state = Arc::clone(&self.runtime_state);
        let active_run_id = Arc::clone(&self.active_run_id);
        let sender = self.sender.lock().unwrap().clone();
        let preferred = lock_setup(&self.setup).record.preferred_engine.clone();
        let backend = Arc::clone(&self.backend);
        let (annotated_targets, annotated_regions) = marks_to_annotations(&marks, display);
        self.rt.spawn(async move {
            let _ =
                tokio::task::spawn_blocking(move || hand_keyboard_back(backend.as_ref())).await;
            let (engine, model) = if fast || preferred.is_some() {
                let report = runtime_state.brain.doctor_report();
                choose_engine(&report, preferred.as_deref(), fast)
            } else {
                (None, None)
            };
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
                annotated_targets,
                annotated_regions,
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
                        let _ = tx.send(HudUpdate::PushMessage(HudChatMessage::assistant(
                            format!("실행을 시작하지 못했어요: {}", body.0),
                        )));
                    }
                }
            }
        });
    }
}

impl HudController for LiveHudController {
    fn on_action(&self, action: HudAction, state: &mut HudState) {
        match action {
            HudAction::ResumeHumanInput {
                ref request_id,
                completed,
            } => {
                if completed {
                    hand_keyboard_back(self.backend.as_ref());
                }
                let accepted = self.runtime_state.resume_human_input(
                    &local_principal(),
                    request_id,
                    completed,
                );
                if answer_handoff(state, &action, accepted) {
                    self.on_action(HudAction::Stop, state);
                }
            }
            HudAction::OpenOnboarding => {
                if state.phase.is_active() {
                    return;
                }
                let setup = lock_setup(&self.setup);
                if setup.is_open() {
                    setup.refresh();
                } else {
                    drop(setup);
                    self.open_setup();
                }
            }
            HudAction::Onboarding { step } => self.setup_step(step, state),
            HudAction::RunTask { task, fast } => {
                let display = state.display_bounds;
                state.apply_local_action(&HudAction::RunTask {
                    task: task.clone(),
                    fast,
                });
                self.start_task(task, fast, Vec::new(), display);
            }
            HudAction::Steer { text } => {
                state.apply_local_action(&HudAction::Steer { text: text.clone() });
                let run_id = self.active_run_id.lock().unwrap().clone();
                if let Some(id) = run_id {
                    self.runtime_state.steer(&id, &text);
                    let backend = Arc::clone(&self.backend);
                    self.rt
                        .spawn_blocking(move || hand_keyboard_back(backend.as_ref()));
                }
                self.memo
                    .add(MemoKind::Steer, &text, false, Some("Starfall HUD"));
                self.reload_memos(state);
            }
            HudAction::Stop => {
                state.apply_local_action(&HudAction::Stop);
                let brain = Arc::clone(&self.runtime_state.brain);
                self.rt.spawn_blocking(move || {
                    let _ = brain.stop();
                });
                *self.active_run_id.lock().unwrap() = None;
            }
            HudAction::Confirm { id, allow } => {
                state.apply_local_action(&HudAction::Confirm {
                    id: id.clone(),
                    allow,
                });
                let runtime_state = Arc::clone(&self.runtime_state);
                let backend = Arc::clone(&self.backend);
                self.rt.spawn_blocking(move || {
                    if allow {
                        hand_keyboard_back(backend.as_ref());
                    }
                    runtime_state.confirm_for(&local_principal(), &id, allow);
                });
            }
            HudAction::AddMemo { text, kind } => {
                let (memo_kind, pinned) = to_runtime_memo_kind(kind);
                let _ = self
                    .memo
                    .add(memo_kind, &text, pinned, Some("Starfall HUD"));
                self.reload_memos(state);
            }
            HudAction::ToggleBubbles | HudAction::DismissAllBubbles | HudAction::ToggleTheme => {
                state.apply_local_action(&action)
            }
            HudAction::DismissBubble { id } => {
                if let Some(PinRequest::Unpin { memo_id, .. }) = pin_request(state, &id) {
                    self.memo.toggle_pin(&memo_id);
                    self.reload_memos(state);
                } else {
                    state.apply_local_action(&HudAction::DismissBubble { id });
                }
            }
            HudAction::TogglePinBubble { id } => match pin_request(state, &id) {
                Some(PinRequest::Create { message_id, text }) => {
                    let saved = self
                        .memo
                        .add(MemoKind::Note, &text, true, Some("Starfall HUD"));
                    if saved.is_some() {
                        state.messages.retain(|message| message.id != message_id);
                        self.reload_memos(state);
                    }
                }
                Some(PinRequest::Repin {
                    message_id,
                    memo_id,
                }) => {
                    self.memo.toggle_pin(&memo_id);
                    state.messages.retain(|message| message.id != message_id);
                    self.reload_memos(state);
                }
                Some(PinRequest::Unpin { memo_id, text }) => {
                    self.memo.toggle_pin(&memo_id);
                    state
                        .messages
                        .push(HudChatMessage::assistant(text).with_memo_id(memo_id));
                    self.reload_memos(state);
                }
                None => {}
            },
            HudAction::OpenAnnotate => {
                state.apply_local_action(&HudAction::OpenAnnotate);
                let backend = Arc::clone(&self.backend);
                let sender = self.sender.lock().unwrap().clone();
                let target = state.display_bounds;
                std::thread::spawn(move || {
                    std::thread::sleep(VEIL_BEFORE_CAPTURE);
                    let captured = capture_display(backend.as_ref(), target);
                    let Some(tx) = sender else {
                        return;
                    };
                    let frame = captured.unwrap_or_else(|err| {
                        let _ = tx.send(HudUpdate::PushMessage(HudChatMessage::assistant(
                            live_backdrop_notice(&err),
                        )));
                        HudFrame::live_backdrop(target)
                    });
                    let _ = tx.send(HudUpdate::EnterAnnotate(frame));
                });
            }
            HudAction::SendAnnotation { marks, note } => {
                let display = state.display_bounds;
                let prompt = format_annotation_prompt(&marks, &note, display);
                let was_running = state.phase.is_active();
                let fast = state.fast_mode;
                state.apply_local_action(&HudAction::SendAnnotation {
                    marks: marks.clone(),
                    note,
                });
                self.memo
                    .add(MemoKind::Annotation, &prompt, false, Some("Annotation"));
                self.reload_memos(state);
                if was_running {
                    if let Some(id) = self.active_run_id.lock().unwrap().clone() {
                        self.runtime_state.steer(&id, &prompt);
                    }
                } else {
                    self.start_task(prompt, fast, marks, display);
                }
            }
            HudAction::ComposerGaze { target } => {
                if !state.phase.is_active() {
                    if let Some(gaze_pt) = target {
                        let bot_pt = Point {
                            x: (gaze_pt.x - 160).max(state.display_bounds.x + 60),
                            y: (gaze_pt.y - 70).max(state.display_bounds.y + 60),
                        };
                        self.overlay.show_bot(
                            state.display_bounds,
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
        }
    }
}

struct CoreHudController {
    rt: tokio::runtime::Runtime,
    backend: Arc<dyn OsBackend>,
    client: CoreClient,
    overlay: OverlayHandle,
    sender: Arc<Mutex<Option<HudEventSender>>>,
    ws_cmd_tx: tokio::sync::mpsc::UnboundedSender<String>,
    ws_cmd_rx: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<String>>>,
}

impl CoreHudController {
    fn new(config: CoreLinkConfig) -> Result<(Arc<Self>, HudLaunchConfig)> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let backend = sf_os::default_backend();
        let (display_bounds, displays) = display_layout(backend.as_ref());
        let client = CoreClient::new(config);
        let _ = client.ensure_session();
        let initial_memos = client.fetch_memory().unwrap_or_default();
        let overlay = OverlayHandle::spawn();
        let (ws_cmd_tx, ws_cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let launch = HudLaunchConfig {
            title: "Constellation Starfall HUD".to_string(),
            display_bounds,
            displays,
            initial_memos,
            initial_messages: vec![HudChatMessage::assistant(
                "Constellation Core 연결됨 — 화면에서 바로 지시하거나 영역을 표시해 보세요.",
            )],
            onboarding: None,
            ..HudLaunchConfig::default()
        };
        let controller = Arc::new(Self {
            rt,
            backend,
            client,
            overlay,
            sender: Arc::new(Mutex::new(None)),
            ws_cmd_tx,
            ws_cmd_rx: Mutex::new(Some(ws_cmd_rx)),
        });
        Ok((controller, launch))
    }

    fn attach_sender(self: &Arc<Self>, sender: HudEventSender) {
        *self.sender.lock().unwrap() = Some(sender.clone());
        if let Some(rx) = self.ws_cmd_rx.lock().unwrap().take() {
            spawn_ws_bridge(&self.rt, self.client.clone(), sender, rx);
        }
    }

    fn dispatch_run(&self, task: String, marks: Vec<AnnotationMark>, display: Rect) {
        let client = self.client.clone();
        let backend = Arc::clone(&self.backend);
        let sender = self.sender.lock().unwrap().clone();
        self.rt.spawn(async move {
            let _ = tokio::task::spawn_blocking(move || hand_keyboard_back(backend.as_ref())).await;
            let result = tokio::task::spawn_blocking(move || client.run_task(&task, &marks, display)).await;
            if let Ok(Err(err)) = result
                && let Some(tx) = sender
            {
                let _ = tx.send(HudUpdate::SetPhase {
                    phase: HudRunPhase::Error,
                    detail: err.to_string(),
                });
                let _ = tx.send(HudUpdate::PushMessage(HudChatMessage::assistant(format!(
                    "Core 실행 요청에 실패했어요: {err}"
                ))));
            }
        });
    }
}

impl HudController for CoreHudController {
    fn on_action(&self, action: HudAction, state: &mut HudState) {
        match action {
            HudAction::RunTask { task, fast } => {
                let display = state.display_bounds;
                state.apply_local_action(&HudAction::RunTask {
                    task: task.clone(),
                    fast,
                });
                self.dispatch_run(task, Vec::new(), display);
            }
            HudAction::Steer { text } => {
                let display = state.display_bounds;
                state.apply_local_action(&HudAction::Steer { text: text.clone() });
                self.dispatch_run(text, Vec::new(), display);
            }
            HudAction::Stop => {
                state.apply_local_action(&HudAction::Stop);
                let client = self.client.clone();
                self.rt.spawn_blocking(move || {
                    let _ = client.stop();
                });
            }
            HudAction::Confirm { id, allow } => {
                state.apply_local_action(&HudAction::Confirm {
                    id: id.clone(),
                    allow,
                });
                let _ = self.ws_cmd_tx.send(ws_confirm_payload(&id, allow));
                let client = self.client.clone();
                let backend = Arc::clone(&self.backend);
                self.rt.spawn_blocking(move || {
                    if allow {
                        hand_keyboard_back(backend.as_ref());
                    }
                    let _ = client.confirm(&id, allow);
                });
            }
            HudAction::ResumeHumanInput {
                ref request_id,
                completed,
            } => {
                if completed {
                    hand_keyboard_back(self.backend.as_ref());
                }
                let sent = self
                    .ws_cmd_tx
                    .send(ws_resume_human_input_payload(request_id, completed))
                    .is_ok();
                if answer_handoff(state, &action, sent) {
                    self.on_action(HudAction::Stop, state);
                }
            }
            HudAction::AddMemo { text, kind } => {
                state.apply_local_action(&HudAction::AddMemo {
                    text: text.clone(),
                    kind,
                });
                let client = self.client.clone();
                let kind_name = match kind {
                    HudMemoKind::Pinned => "pinned",
                    HudMemoKind::Discovery => "finding",
                    HudMemoKind::Annotation => "annotation",
                    HudMemoKind::Steer => "steer",
                    HudMemoKind::Note => "note",
                };
                self.rt.spawn_blocking(move || {
                    let _ = client.add_memory(kind_name, &text);
                });
            }
            HudAction::OpenAnnotate => {
                state.apply_local_action(&HudAction::OpenAnnotate);
                let backend = Arc::clone(&self.backend);
                let sender = self.sender.lock().unwrap().clone();
                let target = state.display_bounds;
                std::thread::spawn(move || {
                    std::thread::sleep(VEIL_BEFORE_CAPTURE);
                    let captured = capture_display(backend.as_ref(), target);
                    let Some(tx) = sender else {
                        return;
                    };
                    let frame = captured.unwrap_or_else(|err| {
                        let _ = tx.send(HudUpdate::PushMessage(HudChatMessage::assistant(
                            live_backdrop_notice(&err),
                        )));
                        HudFrame::live_backdrop(target)
                    });
                    let _ = tx.send(HudUpdate::EnterAnnotate(frame));
                });
            }
            HudAction::SendAnnotation { marks, note } => {
                let display = state.display_bounds;
                let prompt = format_annotation_prompt(&marks, &note, display);
                state.apply_local_action(&HudAction::SendAnnotation {
                    marks: marks.clone(),
                    note,
                });
                let client = self.client.clone();
                let prompt_note = prompt.clone();
                self.rt.spawn_blocking(move || {
                    let _ = client.annotate(&prompt_note);
                });
                self.dispatch_run(prompt, marks, display);
            }
            HudAction::ComposerGaze { target } => {
                if !state.phase.is_active() {
                    if let Some(gaze_pt) = target {
                        let bot_pt = Point {
                            x: (gaze_pt.x - 160).max(state.display_bounds.x + 60),
                            y: (gaze_pt.y - 70).max(state.display_bounds.y + 60),
                        };
                        self.overlay.show_bot(
                            state.display_bounds,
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
            HudAction::ToggleBubbles
            | HudAction::TogglePinBubble { .. }
            | HudAction::DismissBubble { .. }
            | HudAction::DismissAllBubbles
            | HudAction::ToggleTheme => {
                state.apply_local_action(&action);
            }
            HudAction::OpenOnboarding | HudAction::Onboarding { .. } => {}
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

fn display_layout(backend: &dyn OsBackend) -> (Rect, Vec<Rect>) {
    let displays: Vec<Rect> = backend
        .displays()
        .unwrap_or_default()
        .iter()
        .map(display_rect)
        .collect();
    let primary = displays
        .first()
        .copied()
        .unwrap_or_else(|| Rect::new(0, 0, 1920, 1080));
    (primary, displays)
}

fn sample_onboarding() -> OnboardingSnapshot {
    let engine = |id: &str, name: &str, installed: bool, auth_ready: bool| EngineStatus {
        id: id.into(),
        display_name: name.into(),
        binary: id.into(),
        transport: EngineTransport::StreamJson,
        installed,
        auth_ready,
        subscription_zero_token: true,
        resolved_path: None,
        priority: 1,
    };
    let report = DoctorReport {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        permissions: PermissionState {
            accessibility: true,
            screen_recording: false,
            input_monitoring: false,
            tier0_ax_ready: true,
            note: String::new(),
        },
        engines: vec![
            engine("aether", "Aether", true, true),
            engine("codex", "Codex", true, true),
            engine("claude-code", "Claude Code", true, false),
            engine("gemini", "Gemini", false, false),
        ],
        recommended_engine: Some("aether".into()),
        first_run_clicks_required: 1,
    };
    onboarding::snapshot(
        &report,
        &sf_os::default_backend().capability_probes(),
        None,
    )
}

fn preview_config(flags: &Flags) -> HudLaunchConfig {
    let (display_bounds, displays) = display_layout(sf_os::default_backend().as_ref());
    let handoff = flags.preview_handoff.then(|| HudHandoff {
        request_id: "preview".into(),
        prompt:
            "Gmail 로그인/2FA를 직접 입력하신 뒤 '완료 · 계속하기'를 눌러주세요.".into(),
    });
    HudLaunchConfig {
        display_bounds,
        displays,
        initial_messages: vec![HudChatMessage::assistant(
            "받은편지함을 정리하려면 먼저 로그인이 필요해요.",
        )],
        onboarding: flags.preview_onboarding.then(sample_onboarding),
        handoff,
        ..HudLaunchConfig::default()
    }
}

fn main() -> Result<()> {
    #[cfg(target_os = "windows")]
    sf_os::windows::attach_parent_console();
    let flags = Flags::parse(std::env::args().skip(1))?;
    if flags.help {
        println!("{HELP}");
        return Ok(());
    }
    ensure_desktop_path();
    native::install_backend()?;
    if flags.is_preview() {
        return run_hud(preview_config(&flags), Arc::new(StandaloneController));
    }
    if let Some(core_url) = flags.core_url {
        let link = CoreLinkConfig::new(core_url, flags.session, flags.bot)?;
        let (controller, config) = CoreHudController::new(link)?;
        let (window, sender) = create_hud_window(config, controller.clone())?;
        controller.attach_sender(sender);
        return window
            .run()
            .map_err(|err| anyhow::anyhow!("Slint HUD event loop failed: {err}"));
    }
    let (controller, config) = LiveHudController::new(flags.onboarding)?;
    let opens_setup = config.onboarding.is_some();
    let (window, sender) = create_hud_window(config, controller.clone())?;
    controller.attach_sender(sender);
    if opens_setup {
        controller.open_setup();
    }
    window
        .run()
        .map_err(|err| anyhow::anyhow!("Slint HUD event loop failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_protocol::{SafetyAction, SafetyVerdict};
    use std::cell::RefCell;

    fn report(ready: &[&str], recommended: Option<&str>) -> DoctorReport {
        DoctorReport {
            os: "macos".into(),
            arch: "aarch64".into(),
            permissions: PermissionState {
                accessibility: true,
                screen_recording: true,
                input_monitoring: true,
                tier0_ax_ready: true,
                note: String::new(),
            },
            engines: ["aether", "codex", "claude"]
                .into_iter()
                .map(|id| EngineStatus {
                    id: id.into(),
                    display_name: id.into(),
                    binary: id.into(),
                    transport: EngineTransport::JsonRpc,
                    installed: true,
                    auth_ready: ready.contains(&id),
                    subscription_zero_token: true,
                    resolved_path: None,
                    priority: 1,
                })
                .collect(),
            recommended_engine: recommended.map(str::to_string),
            first_run_clicks_required: 1,
        }
    }

    fn picked(engine: &str, model: Option<&str>) -> (Option<String>, Option<String>) {
        (Some(engine.to_string()), model.map(str::to_string))
    }

    #[test]
    fn the_keyboard_goes_back_to_the_topmost_foreign_app_window() {
        let window = |owner: &str, layer: i32, is_own: bool| WindowInfo {
            pid: 7,
            owner_name: owner.into(),
            title: String::new(),
            bounds: Rect::new(0, 0, 400, 300),
            layer,
            is_target: false,
            is_own,
        };
        let stack = [
            window("Starfall", 0, true),
            window("starfall-overlay", 0, false),
            window("Control Center", 25, false),
            window("Mail", 0, false),
            window("Safari", 0, false),
        ];
        assert_eq!(app_behind_the_bar(&stack).unwrap().owner_name, "Mail");
        assert!(app_behind_the_bar(&stack[..3]).is_none());
    }

    #[test]
    fn the_remembered_engine_wins_while_it_is_ready() {
        let all = report(&["aether", "codex", "claude"], Some("codex"));
        assert_eq!(
            choose_engine(&all, Some("claude"), true),
            picked("claude", None)
        );
        assert_eq!(
            choose_engine(&all, Some("claude"), false),
            picked("claude", None)
        );
        assert_eq!(
            choose_engine(&all, Some("codex"), true),
            picked("codex", Some("gpt-6.2-sol"))
        );
    }

    #[test]
    fn an_engine_that_stopped_being_ready_falls_back_to_the_automatic_choice() {
        let without_claude = report(&["aether", "codex"], Some("codex"));
        assert_eq!(
            choose_engine(&without_claude, Some("claude"), true),
            picked("aether", Some("gpt-6-luna"))
        );
        assert_eq!(
            choose_engine(&without_claude, Some("claude"), false),
            (None, None)
        );
        assert_eq!(
            choose_engine(&report(&["codex"], Some("codex")), None, true),
            picked("codex", Some("gpt-6.2-sol"))
        );
    }

    #[test]
    fn flags_are_parsed_and_unknown_ones_are_refused() {
        let parse = |args: &[&str]| Flags::parse(args.iter().map(|arg| arg.to_string()));
        assert_eq!(parse(&[]).unwrap(), Flags::default());
        assert!(parse(&["--onboarding"]).unwrap().onboarding);
        assert!(parse(&["--preview-handoff"]).unwrap().is_preview());
        assert!(parse(&["--preview-onboarding"]).unwrap().is_preview());
        assert!(parse(&["--help"]).unwrap().help);
        assert_eq!(
            parse(&["--core-url", "http://127.0.0.1:4207", "--bot", "kiwi"]).unwrap(),
            Flags {
                core_url: Some("http://127.0.0.1:4207".into()),
                bot: Some("kiwi".into()),
                ..Flags::default()
            }
        );
        assert_eq!(
            parse(&["--core-url=http://127.0.0.1:4207", "--session=hud-9"]).unwrap(),
            Flags {
                core_url: Some("http://127.0.0.1:4207".into()),
                session: Some("hud-9".into()),
                ..Flags::default()
            }
        );
        assert!(parse(&["--core-url"]).is_err());
        assert!(parse(&["--onbording"]).is_err());
        for flag in [
            "--core-url",
            "--session",
            "--bot",
            "--onboarding",
            "--preview-onboarding",
            "--preview-handoff",
            "--help",
        ] {
            assert!(HELP.contains(flag), "{flag}");
        }
    }

    #[test]
    fn a_confirmation_never_shows_the_text_it_is_about() {
        let updates = hud_updates(SessionEvent::ConfirmationRequired {
            confirmation_id: "cf".into(),
            command: ActionCommand::TypeTarget {
                target: "메모".into(),
                text: "hunter2".into(),
            },
            verdict: SafetyVerdict {
                action: SafetyAction::Confirm,
                rule_id: "semantic.irreversible".into(),
                risk_score: 0.9,
                reason: "Confirm a potentially irreversible action".into(),
                effect_class: Some(sf_protocol::EffectClass::Delete),
                elapsed_us: 1,
            },
            timeout_ms: 1,
        });
        let planned = hud_updates(SessionEvent::CommandPlanned {
            seq: 1,
            command: ActionCommand::Paste {
                text: "hunter2".into(),
            },
        });
        for update in updates.iter().chain(&planned) {
            assert!(!format!("{update:?}").contains("hunter2"), "{update:?}");
        }
    }

    #[test]
    fn a_login_request_becomes_a_handoff_and_a_kill_clears_it() {
        let asked = hud_updates(SessionEvent::HumanInputRequired {
            request_id: "human-1".into(),
            run_id: "run".into(),
            prompt: "로그인해 주세요".into(),
        });
        assert_eq!(
            asked,
            vec![HudUpdate::SetHandoff(Some(HudHandoff {
                request_id: "human-1".into(),
                prompt: "로그인해 주세요".into(),
            }))]
        );
        let killed = hud_updates(SessionEvent::Killed {
            reason: "Manual stop".into(),
        });
        assert!(killed.contains(&HudUpdate::SetHandoff(None)));
    }

    #[test]
    fn a_refused_resume_is_admitted_and_a_refused_quit_stops_the_run() {
        let handoff = HudHandoff {
            request_id: "human-1".into(),
            prompt: "로그인".into(),
        };
        let answer = |completed| HudAction::ResumeHumanInput {
            request_id: "human-1".into(),
            completed,
        };
        let mut state = HudState::default();
        state.apply_update(HudUpdate::SetHandoff(Some(handoff)));

        assert!(!answer_handoff(&mut state, &answer(true), false));
        assert!(state.handoff.is_some());
        assert!(!state.handoff_notice.is_empty());

        assert!(answer_handoff(&mut state, &answer(false), false));

        assert!(!answer_handoff(&mut state, &answer(true), true));
        assert!(state.handoff.is_none());
        assert!(state.handoff_notice.is_empty());
    }

    #[test]
    fn setup_is_published_only_when_something_changed_and_stops_when_closed() {
        let (wake, woken) = mpsc::channel();
        let snapshot = |notice: &str| OnboardingSnapshot {
            notice: notice.into(),
            ..sample_onboarding()
        };
        let mut wake = Some(wake);
        let mut probes = ["a", "a", "b", "b"].into_iter();
        let published = RefCell::new(Vec::new());
        watch_setup(
            woken,
            Duration::from_millis(1),
            || {
                let notice = probes.next().unwrap_or_else(|| {
                    wake.take();
                    "b"
                });
                snapshot(notice)
            },
            |seen| published.borrow_mut().push(seen.notice),
        );
        assert_eq!(*published.borrow(), ["a", "b"]);
    }

    #[test]
    fn finishing_or_skipping_setup_closes_the_session_and_records_how() {
        let mut setup = Setup::default();
        let (session, woken) = setup.begin();
        setup.close(true).unwrap();
        assert!(setup.record.skipped && !setup.record.completed);
        assert_ne!(setup.session, session);
        assert_eq!(woken.recv(), Err(mpsc::RecvError));

        setup.begin();
        setup.close(false).unwrap();
        assert!(setup.record.completed && !setup.record.skipped);
    }
}
