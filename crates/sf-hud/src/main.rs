#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod core_hud;
mod launch;

use anyhow::{Result, bail};
use core_hud::CoreHudController;
use launch::LaunchState;
use sf_engine::select_engine;
use sf_hud::annotate::{AnnotationMark, annotation_has_content, format_annotation_prompt};
use sf_hud::bubbles::{PinRequest, pin_request};
use sf_hud::core_link::{CoreAuth, CoreLinkConfig, ends_run, hud_updates, marks_to_annotations};
use sf_hud::instance::{InstanceLock, default_lock_path};
use sf_hud::native;
use sf_hud::onboarding::{
    self, ActivationOutcome, OnboardingAction, OnboardingRecord, OnboardingSnapshot,
    PERMISSION_POLL_INTERVAL,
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
use sf_runtime::server::{ResumeInput, RunInput};
use sf_runtime::{
    BrainConfig, LocalShellExecutor, MemoEntry, MemoKind, MemoStore, Principal, RuntimeState,
    SkillCache, StarfallBrain,
};
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

const FROZEN_FRAME_MAX_EDGE: u32 = 8192;
const VEIL_BEFORE_CAPTURE: Duration = Duration::from_millis(120);
const AUTH_WAIT: Duration = Duration::from_secs(5);
const HELP: &str = r#"starfall-hud — Starfall 데스크톱 HUD

  --core-url <URL>       Constellation Core 서버에 직접 연결해요 (단일 TCC·세션 공유)
  --session <ID>         연결할 Constellation Starfall 세션 ID를 지정해요
  --bot <ID>             연결할 봇 ID를 지정해요 (bot-<ID> 세션 공유)
  --auth-stdin           앱 인증을 표준 입력의 JSON 한 줄로 받아요 ({"cookie":"...","origin":"..."})
  --onboarding           설정 카드를 열면서 시작해요
  --preview-onboarding   예시 데이터로 설정 카드만 보여줘요 (에이전트를 실행하지 않아요)
  --preview-handoff      예시 데이터로 직접 입력 말풍선만 보여줘요 (에이전트를 실행하지 않아요)
  --help                 이 도움말을 보여줘요"#;

type Emit = Arc<dyn Fn(HudUpdate) + Send + Sync>;

fn kept_draft(draft: Option<u64>) -> &'static str {
    if draft.is_some() {
        " 그린 표시는 남아 있으니 화면 주석을 다시 열어 보내 주세요."
    } else {
        ""
    }
}

fn assistant(text: impl Into<String>) -> HudUpdate {
    HudUpdate::PushMessage(HudChatMessage::assistant(text))
}

fn stored<T>(state: &mut HudState, saved: Result<T>) -> Option<T> {
    saved
        .map_err(|err| {
            state.apply_update(assistant(format!("메모를 저장하지 못했어요: {err:#}")));
        })
        .ok()
}

fn opened<T>(store: Option<Result<T>>, failure: &str, notices: &mut Vec<String>) -> Option<T> {
    store?
        .map_err(|err| notices.push(format!("{failure}: {err:#}")))
        .ok()
}

fn claim_instance(path: &Path) -> Result<Option<InstanceLock>> {
    InstanceLock::acquire(path)
        .map_err(|err| anyhow::anyhow!("HUD 중복 실행을 확인하지 못해 시작하지 않았어요: {err}"))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Flags {
    core_url: Option<String>,
    session: Option<String>,
    bot: Option<String>,
    auth_stdin: bool,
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
                        let val = iter.next().ok_or_else(|| {
                            anyhow::anyhow!("--core-url 뒤에 주소가 필요해요\n\n{HELP}")
                        })?;
                        flags.core_url = Some(val);
                    }
                    "--session" => {
                        let val = iter.next().ok_or_else(|| {
                            anyhow::anyhow!("--session 뒤에 세션 ID가 필요해요\n\n{HELP}")
                        })?;
                        flags.session = Some(val);
                    }
                    "--bot" => {
                        let val = iter.next().ok_or_else(|| {
                            anyhow::anyhow!("--bot 뒤에 봇 ID가 필요해요\n\n{HELP}")
                        })?;
                        flags.bot = Some(val);
                    }
                    "--auth-stdin" => flags.auth_stdin = true,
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

fn composer_gaze(overlay: &OverlayHandle, state: &HudState, target: Option<Point>) {
    let Some(gaze) = target else {
        overlay.hide();
        return;
    };
    if state.phase.is_active() {
        return;
    }
    let bot = Point {
        x: (gaze.x - 160).max(state.display_bounds.x + 60),
        y: (gaze.y - 70).max(state.display_bounds.y + 60),
    };
    overlay.show_bot(
        state.display_bounds,
        Some(bot),
        false,
        Some(gaze),
        OverlayPhase::Observing,
    );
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
    }
}

struct LiveHudController {
    rt: tokio::runtime::Runtime,
    backend: Arc<dyn OsBackend>,
    runtime_state: Arc<RuntimeState>,
    memo: MemoStore,
    overlay: OverlayHandle,
    sender: Mutex<Option<HudEventSender>>,
    emit: Mutex<Option<Emit>>,
    active_run_id: Arc<Mutex<Option<String>>>,
    setup: Arc<Mutex<Setup>>,
    shield: Arc<HudShield>,
    launches: Arc<LaunchState>,
    hand_back: Arc<dyn Fn() + Send + Sync>,
}

impl LiveHudController {
    fn new(force_setup: bool) -> Result<(Arc<Self>, HudLaunchConfig)> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let backend = sf_os::default_backend();
        let (display_bounds, displays) = display_layout(backend.as_ref());
        let mut notices = Vec::new();
        let memo = opened(
            MemoStore::default_path().map(MemoStore::with_path),
            "메모를 불러오지 못했어요. 이번 실행의 메모는 저장되지 않아요",
            &mut notices,
        )
        .unwrap_or_default();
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
        if let Some(skills) = opened(
            SkillCache::default_cache_path().map(SkillCache::with_path),
            "학습한 작업 기록을 불러오지 못했어요",
            &mut notices,
        ) {
            brain = brain.with_skill_cache(skills);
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
            initial_messages: std::iter::once(
                "Starfall 준비 완료 — GUI·CLI·메모·주석까지 한 번에 시켜보세요.".to_string(),
            )
            .chain(notices)
            .map(HudChatMessage::assistant)
            .collect(),
            onboarding,
            ..HudLaunchConfig::default()
        };
        let hand_back = {
            let backend = Arc::clone(&backend);
            Arc::new(move || hand_keyboard_back(backend.as_ref()))
        };
        let controller = Arc::new(Self {
            rt,
            backend,
            runtime_state,
            memo,
            overlay,
            sender: Mutex::new(None),
            emit: Mutex::new(None),
            active_run_id: Arc::default(),
            setup: Arc::new(Mutex::new(setup)),
            shield,
            launches: Arc::default(),
            hand_back,
        });
        Ok((controller, config))
    }

    fn attach_sender(self: &Arc<Self>, sender: HudEventSender) {
        *self.sender.lock().unwrap() = Some(sender.clone());
        self.shield.attach(sender.clone());
        let emit: Emit = Arc::new(move |update| {
            let _ = sender.send(update);
        });
        *self.emit.lock().unwrap() = Some(Arc::clone(&emit));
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
                    emit(update);
                }
                if changes_memos {
                    let memos = memo.list().into_iter().map(to_hud_memo).collect();
                    emit(HudUpdate::SetMemos(memos));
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

    fn emitter(&self) -> Emit {
        let emit = self.emit.lock().unwrap().clone();
        emit.unwrap_or_else(|| Arc::new(|_| {}))
    }

    fn steer(
        &self,
        note: &str,
        targets: Vec<String>,
        regions: Vec<Rect>,
    ) -> std::result::Result<(), &'static str> {
        if self.launches.pending() {
            return Err("작업을 시작하는 중이라 아직 받지 못해요. 잠시 뒤 다시 보내 주세요.");
        }
        let run_id = self.active_run_id.lock().unwrap().clone();
        let run_id = run_id.ok_or("진행 중인 작업을 찾지 못했어요.")?;
        if self
            .runtime_state
            .steer_with_intent(&run_id, note, targets, regions)
        {
            Ok(())
        } else {
            Err("실행 중인 작업이 추가 지시를 받지 않았어요.")
        }
    }

    fn start_task(
        &self,
        task: String,
        fast: bool,
        marks: Vec<AnnotationMark>,
        display: Rect,
        draft: Option<u64>,
    ) {
        let runtime_state = Arc::clone(&self.runtime_state);
        let active_run_id = Arc::clone(&self.active_run_id);
        let emit = self.emitter();
        let preferred = lock_setup(&self.setup).record.preferred_engine.clone();
        let hand_back = Arc::clone(&self.hand_back);
        let (annotated_targets, annotated_regions) = marks_to_annotations(&marks, display);
        let launch = self.launches.begin();
        self.rt.spawn_blocking(move || {
            hand_back();
            let (engine, model) = if fast || preferred.is_some() {
                let report = runtime_state.brain.doctor_report();
                let chosen = select_engine(
                    &report.engines,
                    report.recommended_engine.as_deref(),
                    preferred.as_deref(),
                    fast,
                );
                (
                    chosen.engine.map(str::to_string),
                    chosen.model.map(str::to_string),
                )
            } else {
                (None, None)
            };
            let input = RunInput {
                task,
                mode: Some(InputMode::Drive),
                engine,
                model,
                max_turns: Some(12),
                max_turns_hard: Some(32),
                step_profile: Some(StepProfile::Gui),
                annotated_targets,
                annotated_regions,
                ..RunInput::default()
            };
            let outcome =
                launch.admit(|| {
                    let started = tokio::runtime::Handle::current()
                        .block_on(runtime_state.start_run(local_principal(), None, input));
                    if let Ok(status) = &started {
                        *active_run_id.lock().unwrap() = Some(status.run_id.clone());
                    }
                    started
                });
            if let Some(id) = draft {
                let delivered = matches!(outcome, Some(Ok(_)));
                emit(HudUpdate::AnnotationSettled { id, delivered });
            }
            if let Some(Err((_, body))) = outcome {
                emit(HudUpdate::SetPhase {
                    phase: HudRunPhase::Error,
                    detail: body.0.to_string(),
                });
                emit(assistant(format!(
                    "실행을 시작하지 못했어요: {}{}",
                    body.0,
                    kept_draft(draft)
                )));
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
                    (self.hand_back)();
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
                self.start_task(task, fast, Vec::new(), display, None);
            }
            HudAction::Steer { text } => {
                state.apply_local_action(&HudAction::Steer { text: text.clone() });
                match self.steer(&text, Vec::new(), Vec::new()) {
                    Ok(()) => {
                        let hand_back = Arc::clone(&self.hand_back);
                        self.rt.spawn_blocking(move || hand_back());
                    }
                    Err(reason) => state.apply_update(assistant(format!(
                        "추가 지시를 전달하지 못했어요. {reason}"
                    ))),
                }
                let saved = self
                    .memo
                    .add(MemoKind::Steer, &text, false, Some("Starfall HUD"));
                stored(state, saved);
                self.reload_memos(state);
            }
            HudAction::Stop => {
                if !state.begin_stop() {
                    return;
                }
                self.launches.cancel();
                let launches = Arc::clone(&self.launches);
                let brain = Arc::clone(&self.runtime_state.brain);
                let active_run_id = Arc::clone(&self.active_run_id);
                let emit = self.emitter();
                self.rt.spawn_blocking(move || {
                    let stopped = launches.stop(
                        || {},
                        || {
                            let stopped = brain.stop();
                            *active_run_id.lock().unwrap() = None;
                            stopped
                        },
                    );
                    emit(match stopped {
                        Ok(()) => HudUpdate::StopConfirmed,
                        Err(err) => HudUpdate::StopFailed {
                            message: format!("중지하면서 문제가 생겼어요: {err:#}"),
                        },
                    });
                });
            }
            HudAction::Confirm { id, allow } => {
                if !state.begin_confirm(&id) {
                    return;
                }
                let runtime_state = Arc::clone(&self.runtime_state);
                let hand_back = Arc::clone(&self.hand_back);
                let emit = self.emitter();
                self.rt.spawn_blocking(move || {
                    if allow {
                        hand_back();
                    }
                    emit(
                        if runtime_state.confirm_for(&local_principal(), &id, allow) {
                            HudUpdate::ConfirmAnswered { id, allow }
                        } else {
                            HudUpdate::ConfirmFailed {
                                id,
                                message: "이미 만료됐거나 끝난 승인 요청이라 전달하지 못했어요."
                                    .to_string(),
                            }
                        },
                    );
                });
            }
            HudAction::ToggleBubbles | HudAction::DismissAllBubbles | HudAction::ToggleTheme => {
                state.apply_local_action(&action)
            }
            HudAction::DismissBubble { id } => {
                if let Some(PinRequest::Unpin { memo_id, .. }) = pin_request(state, &id) {
                    stored(state, self.memo.toggle_pin(&memo_id));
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
                    match stored(state, saved) {
                        Some(Some(_)) => {
                            state.messages.retain(|message| message.id != message_id);
                            self.reload_memos(state);
                        }
                        Some(None) => state.apply_update(assistant(
                            "비밀값으로 보이는 내용은 메모에 저장하지 않아요.",
                        )),
                        None => {}
                    }
                }
                Some(PinRequest::Repin {
                    message_id,
                    memo_id,
                }) => {
                    if stored(state, self.memo.toggle_pin(&memo_id)).is_some() {
                        state.messages.retain(|message| message.id != message_id);
                        self.reload_memos(state);
                    }
                }
                Some(PinRequest::Unpin { memo_id, text }) => {
                    if stored(state, self.memo.toggle_pin(&memo_id)).is_some() {
                        state
                            .messages
                            .push(HudChatMessage::assistant(text).with_memo_id(memo_id));
                        self.reload_memos(state);
                    }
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
                if !annotation_has_content(&marks, &note) {
                    return;
                }
                let display = state.display_bounds;
                let prompt = format_annotation_prompt(&marks, &note, display);
                let was_running = state.phase.is_active();
                let fast = state.fast_mode;
                let draft = state.stash_annotation(&marks, &note);
                state.apply_local_action(&HudAction::SendAnnotation {
                    marks: marks.clone(),
                    note,
                });
                let saved = self
                    .memo
                    .add(MemoKind::Annotation, &prompt, false, Some("Annotation"));
                stored(state, saved);
                self.reload_memos(state);
                if was_running {
                    let (targets, regions) = marks_to_annotations(&marks, display);
                    let sent = self.steer(&prompt, targets, regions);
                    state.apply_update(HudUpdate::AnnotationSettled {
                        id: draft,
                        delivered: sent.is_ok(),
                    });
                    if let Err(reason) = sent {
                        state.apply_update(assistant(format!(
                            "추가 지시를 전달하지 못했어요. {reason}{}",
                            kept_draft(Some(draft))
                        )));
                    }
                } else {
                    self.start_task(prompt, fast, marks, display, Some(draft));
                }
            }
            HudAction::ComposerGaze { target } => composer_gaze(&self.overlay, state, target),
            HudAction::ResumeRun => {
                if state.phase != HudRunPhase::Paused {
                    return;
                }
                let run_id = self.active_run_id.lock().unwrap().clone();
                state.apply_local_action(&HudAction::ResumeRun);
                let runtime_state = Arc::clone(&self.runtime_state);
                let active_run_id = Arc::clone(&self.active_run_id);
                let hand_back = Arc::clone(&self.hand_back);
                let emit = self.emitter();
                let launch = self.launches.begin();
                self.rt.spawn_blocking(move || {
                    hand_back();
                    let input = ResumeInput {
                        run_id,
                        ..ResumeInput::default()
                    };
                    let outcome = launch.admit(|| {
                        let resumed = tokio::runtime::Handle::current()
                            .block_on(runtime_state.resume_run(local_principal(), input));
                        if let Ok(status) = &resumed {
                            *active_run_id.lock().unwrap() = Some(status.run_id.clone());
                        }
                        resumed
                    });
                    if let Some(Err((_, body))) = outcome {
                        emit(HudUpdate::SetPhase {
                            phase: HudRunPhase::Paused,
                            detail: body.0.to_string(),
                        });
                        emit(assistant(format!("작업을 이어가지 못했어요: {}", body.0)));
                    }
                });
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
    onboarding::snapshot(&report, &sf_os::default_backend().capability_probes(), None)
}

fn preview_config(flags: &Flags) -> HudLaunchConfig {
    let (display_bounds, displays) = display_layout(sf_os::default_backend().as_ref());
    let handoff = flags.preview_handoff.then(|| HudHandoff {
        request_id: "preview".into(),
        prompt: "Gmail 로그인/2FA를 직접 입력하신 뒤 '완료 · 계속하기'를 눌러주세요.".into(),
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

fn read_auth_line() -> Result<CoreAuth> {
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = std::io::stdin().read_line(&mut line);
        let _ = sent.send(read.map(|_| line));
    });
    let line = received
        .recv_timeout(AUTH_WAIT)
        .map_err(|_| anyhow::anyhow!("--auth-stdin 입력을 기다리다 시간이 지났어요"))??;
    CoreAuth::from_json_line(&line)
}

fn main() -> Result<()> {
    #[cfg(target_os = "windows")]
    sf_os::windows::attach_parent_console();
    let flags = Flags::parse(std::env::args().skip(1))?;
    if flags.help {
        println!("{HELP}");
        return Ok(());
    }
    let auth = flags.auth_stdin.then(|| {
        read_auth_line().unwrap_or_else(|err| {
            eprintln!("{err}");
            CoreAuth::default()
        })
    });
    ensure_desktop_path();
    native::install_backend()?;
    if flags.is_preview() {
        return run_hud(preview_config(&flags), Arc::new(StandaloneController));
    }
    let mode = if flags.core_url.is_some() {
        "core"
    } else {
        "standalone"
    };
    let Some(_instance) = claim_instance(&default_lock_path(mode))? else {
        eprintln!("Starfall HUD가 이미 실행 중이에요.");
        return Ok(());
    };
    if let Some(core_url) = flags.core_url {
        let link = CoreLinkConfig::new(core_url, flags.session, flags.bot)?
            .with_auth(auth.unwrap_or_default());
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
    fn flags_are_parsed_and_unknown_ones_are_refused() {
        let parse = |args: &[&str]| Flags::parse(args.iter().map(|arg| arg.to_string()));
        assert_eq!(parse(&[]).unwrap(), Flags::default());
        assert!(parse(&["--onboarding"]).unwrap().onboarding);
        assert!(parse(&["--preview-handoff"]).unwrap().is_preview());
        assert!(parse(&["--preview-onboarding"]).unwrap().is_preview());
        assert!(parse(&["--help"]).unwrap().help);
        assert!(parse(&["--auth-stdin"]).unwrap().auth_stdin);
        assert!(parse(&["--auth-stdin={}"]).is_err());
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
            "--auth-stdin",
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

    struct Live {
        controller: Arc<LiveHudController>,
        updates: mpsc::Receiver<HudUpdate>,
        state: HudState,
    }

    impl Live {
        fn new(memo: MemoStore, hand_back: Arc<dyn Fn() + Send + Sync>) -> Self {
            let backend: Arc<dyn OsBackend> = Arc::new(sf_os::MockOsBackend::new());
            let brain = StarfallBrain::new(
                Arc::clone(&backend),
                BrainConfig {
                    engine: Some("demo".into()),
                    ..BrainConfig::default()
                },
            );
            let (sent, updates) = mpsc::channel();
            let emit: Emit = Arc::new(move |update| {
                let _ = sent.send(update);
            });
            let controller = Arc::new(LiveHudController {
                rt: tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .unwrap(),
                backend,
                runtime_state: Arc::new(RuntimeState::new(Arc::new(brain))),
                memo,
                overlay: OverlayHandle::noop(),
                sender: Mutex::new(None),
                emit: Mutex::new(Some(emit)),
                active_run_id: Arc::default(),
                setup: Arc::new(Mutex::new(Setup::default())),
                shield: Arc::default(),
                launches: Arc::default(),
                hand_back,
            });
            Self {
                controller,
                updates,
                state: HudState::default(),
            }
        }

        fn act(&mut self, action: HudAction) {
            self.controller.on_action(action, &mut self.state);
        }

        fn said(&self, part: &str) -> bool {
            self.state.messages.iter().any(|m| m.text.contains(part))
        }

        fn drain(self) -> Vec<HudUpdate> {
            self.controller.emit.lock().unwrap().take();
            self.updates.iter().collect()
        }
    }

    fn held() -> (
        Arc<dyn Fn() + Send + Sync>,
        mpsc::Receiver<()>,
        mpsc::Sender<()>,
    ) {
        let (entered, inside) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let hand_back = Arc::new(move || {
            let _ = entered.send(());
            let _ = released.lock().unwrap().recv();
        });
        (hand_back, inside, release)
    }

    const WAIT: Duration = Duration::from_secs(10);

    #[test]
    fn a_stop_before_the_launch_gate_keeps_the_run_from_starting() {
        let (hand_back, inside, release) = held();
        let mut live = Live::new(MemoStore::new(), hand_back);
        let mut events = live.controller.runtime_state.brain.subscribe();
        live.act(HudAction::RunTask {
            task: "메일 열어 줘".into(),
            fast: false,
        });
        inside.recv_timeout(WAIT).unwrap();
        live.act(HudAction::Steer {
            text: "먼저 받은편지함".into(),
        });
        assert!(live.said("시작하는 중"), "{:?}", live.state.messages);

        live.act(HudAction::Stop);
        assert_eq!(live.state.phase, HudRunPhase::Stopping);
        let stopped = live.updates.recv_timeout(WAIT).unwrap();
        assert_eq!(stopped, HudUpdate::StopConfirmed);
        release.send(()).unwrap();
        let controller = Arc::clone(&live.controller);
        assert_eq!(live.drain(), Vec::new());
        assert_eq!(*controller.active_run_id.lock().unwrap(), None);
        while let Ok(event) = events.try_recv() {
            assert!(
                !matches!(event, SessionEvent::StatusChanged { .. }),
                "{event:?}"
            );
        }
    }

    #[test]
    fn a_stop_before_the_launch_gate_keeps_the_run_from_resuming() {
        for stops in [false, true] {
            let (hand_back, inside, release) = held();
            let mut live = Live::new(MemoStore::new(), hand_back);
            live.state.phase = HudRunPhase::Paused;
            live.act(HudAction::ResumeRun);
            inside.recv_timeout(WAIT).unwrap();
            if stops {
                live.act(HudAction::Stop);
                let stopped = live.updates.recv_timeout(WAIT).unwrap();
                assert_eq!(stopped, HudUpdate::StopConfirmed);
            }
            release.send(()).unwrap();
            assert_eq!(live.drain().is_empty(), stops);
        }
    }

    #[test]
    fn refused_steers_and_expired_approvals_are_admitted_and_the_drawing_is_kept() {
        let mut live = Live::new(MemoStore::new(), Arc::new(|| {}));
        live.state.phase = HudRunPhase::Acting;
        *live.controller.active_run_id.lock().unwrap() = Some("run-gone".into());
        live.act(HudAction::Steer {
            text: "아카이브도".into(),
        });
        assert!(live.said("받지 않았어요"), "{:?}", live.state.messages);

        let mark = AnnotationMark::point(1, 0.5, 0.5, "여기");
        live.act(HudAction::SendAnnotation {
            marks: vec![mark.clone()],
            note: String::new(),
        });
        live.state.apply_local_action(&HudAction::OpenAnnotate);
        live.state
            .apply_update(HudUpdate::EnterAnnotate(HudFrame::live_backdrop(
                live.state.display_bounds,
            )));
        assert_eq!(live.state.annotation.marks, vec![mark]);

        live.state.apply_update(HudUpdate::SetConfirmation(Some(
            sf_hud::state::HudConfirmation {
                id: "cf-old".into(),
                title: String::new(),
                detail: String::new(),
                risk_label: String::new(),
            },
        )));
        live.act(HudAction::Confirm {
            id: "cf-old".into(),
            allow: true,
        });
        let answer = live.updates.recv_timeout(WAIT).unwrap();
        assert!(
            matches!(answer, HudUpdate::ConfirmFailed { .. }),
            "{answer:?}"
        );
        live.state.apply_update(answer);
        assert!(live.state.confirmation.is_some());
        assert!(!live.said("허용했어요"));
    }

    #[test]
    fn a_memo_that_cannot_be_written_is_reported_and_the_bubble_stays() {
        let dir = std::env::temp_dir().join(format!("sf-hud-memo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("memo.json");
        let memo = MemoStore::with_path(path.clone()).unwrap();
        std::fs::create_dir(&path).unwrap();
        let mut live = Live::new(memo, Arc::new(|| {}));
        live.state.apply_update(assistant("남길 답장"));
        let id = live.state.messages[0].id.clone();
        live.act(HudAction::TogglePinBubble { id: id.clone() });
        assert!(live.said("저장하지 못했어요"), "{:?}", live.state.messages);
        assert!(live.state.messages.iter().any(|m| m.id == id));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lock_that_cannot_be_checked_refuses_to_start() {
        assert!(claim_instance(&std::env::temp_dir()).is_err());
    }
}
