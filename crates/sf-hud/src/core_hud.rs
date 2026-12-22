use crate::{app_behind_the_bar, choose_engine, composer_gaze, display_layout, display_rect};
use anyhow::Result;
use sf_hud::annotate::{AnnotationMark, annotation_has_content, format_annotation_prompt};
use sf_hud::bubbles::{PinRequest, pin_request};
use sf_hud::core_link::{
    CORE_PRIMARY_DISPLAY_ID, CoreClient, CoreLinkConfig, CoreLinkEvent, RunRequest, ends_run,
    hud_updates, run_id_of, run_ws_loop, ws_resume_human_input_payload,
};
use sf_hud::state::{
    HudAction, HudChatMessage, HudConnection, HudController, HudFrame, HudLaunchConfig,
    HudMemoKind, HudRunPhase, HudRunSnapshot, HudState, HudUpdate, describe_command,
};
use sf_hud::{HudEventSender, HudShield, native};
use sf_os::OsBackend;
use sf_overlay::{OverlayHandle, OverlayPhase};
use sf_protocol::{
    ActionCommand, DisplayInfo, DoctorReport, Point, Rect, RunState, SafetyAction, SessionEvent,
};
use sf_runtime::DispatchShield;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const SHIELD_LIMIT: Duration = Duration::from_secs(4);
const CONNECTED: &str = "Constellation Core 연결됨. 화면에서 바로 지시하거나 영역을 표시해 보세요.";
const AUTH_REQUIRED: &str = "Core 인증이 필요해요. Constellation 앱에서 HUD를 다시 열어 주세요.";
const STOP_BEFORE_QUIT_FAILED: &str =
    "작업을 중지하지 못해 종료하지 않았어요. 한 번 더 종료하면 작업을 남겨 두고 HUD만 닫아요.";

type Emit = Arc<dyn Fn(HudUpdate) + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn memo_kind_name(kind: HudMemoKind) -> &'static str {
    match kind {
        HudMemoKind::Pinned => "pinned",
        HudMemoKind::Discovery => "finding",
        HudMemoKind::Annotation => "annotation",
        HudMemoKind::Steer => "steer",
        HudMemoKind::Note => "note",
    }
}

fn pointer_points(command: &ActionCommand) -> Option<Vec<Point>> {
    use ActionCommand::*;
    match *command {
        Click { x, y, .. } | DoubleClick { x, y } | Move { x, y } | Scroll { x, y, .. } => {
            Some(vec![Point { x, y }])
        }
        Drag { x1, y1, x2, y2 } => Some(vec![Point { x: x1, y: y1 }, Point { x: x2, y: y2 }]),
        ClickRef { .. }
        | ClickTarget { .. }
        | TypeRef { .. }
        | TypeTarget { .. }
        | PasteRef { .. }
        | PasteTarget { .. }
        | FocusRef { .. }
        | FocusTarget { .. }
        | FillSecret { .. }
        | HoldMouse { .. }
        | ReleaseMouse => Some(Vec::new()),
        _ => None,
    }
}

fn releases_shield(event: &SessionEvent) -> bool {
    match event {
        SessionEvent::CommandExecuted { .. }
        | SessionEvent::ConfirmationRequired { .. }
        | SessionEvent::HumanInputRequired { .. }
        | SessionEvent::Killed { .. } => true,
        SessionEvent::SafetyChecked { verdict, .. } => verdict.action == SafetyAction::Deny,
        SessionEvent::StatusChanged { status } => status.state != RunState::Running,
        _ => false,
    }
}

struct Desktop {
    backend: Arc<dyn OsBackend>,
    overlay: OverlayHandle,
    activate: fn(u32) -> bool,
    quit: Box<dyn Fn() + Send + Sync>,
}

struct Job {
    text: String,
    marks: Vec<AnnotationMark>,
    display: Rect,
    display_id: u32,
    fast: bool,
    draft: Option<u64>,
    generation: u64,
}

struct CoreShared {
    client: CoreClient,
    shield: HudShield,
    emit: Mutex<Option<Emit>>,
    commands: UnboundedSender<String>,
    run_id: Mutex<Option<String>>,
    ended_run_id: Mutex<Option<String>>,
    launch_gate: Mutex<()>,
    launching: AtomicUsize,
    generation: AtomicU64,
    engines: Mutex<Option<DoctorReport>>,
    display: Mutex<Rect>,
    pointer: Mutex<Option<Point>>,
    greeted: AtomicBool,
    quit_requested: AtomicBool,
    quit_anyway: AtomicBool,
    desktop: Desktop,
}

impl CoreShared {
    fn emit(&self, update: HudUpdate) {
        let emit = lock(&self.emit).clone();
        if let Some(emit) = emit {
            emit(update);
        }
    }

    fn say(&self, text: impl Into<String>) {
        self.emit(HudUpdate::PushMessage(HudChatMessage::assistant(text)));
    }

    fn hand_keyboard_back(&self) {
        let windows = self.desktop.backend.windows(None).unwrap_or_default();
        if let Some(behind) = app_behind_the_bar(&windows) {
            (self.desktop.activate)(behind.pid);
        }
    }

    fn stopped_since(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) != generation
    }

    fn settle_draft(&self, draft: Option<u64>, delivered: bool) {
        if let Some(id) = draft {
            self.emit(HudUpdate::AnnotationSettled { id, delivered });
        }
    }

    fn engine_for(&self, fast: bool) -> (Option<String>, Option<String>) {
        if !fast {
            return (None, None);
        }
        let known = lock(&self.engines).clone();
        known
            .or_else(|| self.client.fetch_doctor().ok())
            .map_or((None, None), |report| choose_engine(&report, None, true))
    }

    fn started(&self, answer: &serde_json::Value) {
        if let Some(id) = run_id_of(answer)
            && *lock(&self.ended_run_id) != Some(id.clone())
        {
            *lock(&self.run_id) = Some(id);
        }
    }

    fn launch(&self, job: Job) {
        let (engine, model) = self.engine_for(job.fast);
        let outcome = {
            let _gate = lock(&self.launch_gate);
            if self.stopped_since(job.generation) {
                None
            } else {
                let sent = self.client.target_display(job.display_id).and_then(|()| {
                    self.client.run_task(&RunRequest {
                        task: &job.text,
                        marks: &job.marks,
                        display: job.display,
                        annotated: job.draft.is_some(),
                        fast: job.fast,
                        engine,
                        model,
                    })
                });
                if let Ok(answer) = &sent {
                    self.started(answer);
                }
                Some(sent)
            }
        };
        self.launching.fetch_sub(1, Ordering::SeqCst);
        match outcome {
            Some(Ok(_)) => self.settle_draft(job.draft, true),
            Some(Err(err)) => {
                self.settle_draft(job.draft, false);
                self.emit(HudUpdate::SetPhase {
                    phase: HudRunPhase::Error,
                    detail: err.to_string(),
                });
                self.say(format!(
                    "실행을 시작하지 못했어요. {err}{}",
                    kept_draft(job.draft)
                ));
                if err.status.is_none() {
                    self.resync();
                }
            }
            None => self.settle_draft(job.draft, false),
        }
    }

    fn steer(&self, job: Job) {
        drop(lock(&self.launch_gate));
        if self.stopped_since(job.generation) {
            self.settle_draft(job.draft, false);
            return;
        }
        let known = lock(&self.run_id).clone();
        let run_id = known.or_else(|| {
            self.client
                .fetch_snapshot()
                .ok()
                .filter(HudRunSnapshot::is_live)
                .and_then(|snapshot| snapshot.controllable_run_id())
        });
        let failure = match run_id {
            None => Some("진행 중인 작업을 찾지 못했어요".to_string()),
            Some(run_id) => self
                .client
                .steer(
                    &run_id,
                    &job.text,
                    &job.marks,
                    job.display,
                    job.draft.is_some(),
                )
                .err()
                .map(|err| err.to_string()),
        };
        self.settle_draft(job.draft, failure.is_none());
        if let Some(reason) = failure {
            self.say(format!(
                "추가 지시를 전달하지 못했어요. {reason}{}",
                kept_draft(job.draft)
            ));
        }
    }

    fn resume(&self, generation: u64) {
        let outcome = {
            let _gate = lock(&self.launch_gate);
            if self.stopped_since(generation) {
                None
            } else {
                let run_id = lock(&self.run_id).clone();
                let resumed = self.client.resume(run_id.as_deref());
                if let Ok(answer) = &resumed {
                    self.started(answer);
                }
                Some(resumed)
            }
        };
        self.launching.fetch_sub(1, Ordering::SeqCst);
        if let Some(Err(err)) = outcome {
            self.emit(HudUpdate::SetPhase {
                phase: HudRunPhase::Paused,
                detail: err.to_string(),
            });
            self.say(format!("작업을 이어가지 못했어요. {err}"));
        }
    }

    fn halt(&self) -> std::result::Result<(), String> {
        let _gate = match self.launch_gate.try_lock() {
            Ok(gate) => gate,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                let _ = self.client.stop();
                lock(&self.launch_gate)
            }
        };
        if self.client.stop().map_err(|err| err.to_string())? {
            return Ok(());
        }
        let snapshot = self
            .client
            .fetch_snapshot()
            .map_err(|err| err.to_string())?;
        if snapshot.is_live() {
            return Err("Core에서 작업이 아직 실행 중이에요".to_string());
        }
        Ok(())
    }

    fn stop(&self) {
        let halted = self.halt();
        let quitting = self.quit_requested.swap(false, Ordering::SeqCst);
        match halted {
            Ok(()) => {
                *lock(&self.run_id) = None;
                self.stand_down();
                self.emit(HudUpdate::StopConfirmed);
                if quitting {
                    (self.desktop.quit)();
                }
            }
            Err(reason) => {
                let message = if quitting {
                    self.quit_anyway.store(true, Ordering::SeqCst);
                    format!("{STOP_BEFORE_QUIT_FAILED} {reason}")
                } else {
                    format!("중지하지 못했어요. 작업이 계속되고 있을 수 있어요. {reason}")
                };
                self.emit(HudUpdate::StopFailed { message });
            }
        }
    }

    fn confirm(&self, id: String, allow: bool) {
        if allow {
            self.hand_keyboard_back();
        }
        match self.client.confirm(&id, allow) {
            Ok(()) => self.emit(HudUpdate::ConfirmAnswered { id, allow }),
            Err(err) => {
                self.emit(HudUpdate::ConfirmFailed {
                    id,
                    message: format!("승인 응답을 전달하지 못했어요. {err}"),
                });
                if err.status == Some(404) {
                    self.resync();
                }
            }
        }
    }

    fn answer_handoff(&self, request_id: String, completed: bool) {
        if completed {
            self.hand_keyboard_back();
        }
        match self.client.resume_human_input(&request_id, completed) {
            Ok(()) => self.emit(HudUpdate::HandoffAnswered { request_id }),
            Err(err) if err.is_unsupported() => {
                let queued = self
                    .commands
                    .send(ws_resume_human_input_payload(&request_id, completed))
                    .is_ok();
                self.emit(HudUpdate::HandoffNotice {
                    message: if queued {
                        "응답을 보냈어요. Core가 이어받으면 이 카드가 닫혀요.".to_string()
                    } else {
                        "연결이 끊겨 응답을 전달하지 못했어요.".to_string()
                    },
                });
            }
            Err(err) => self.emit(HudUpdate::HandoffNotice {
                message: format!("이어서 진행하지 못했어요. {err}"),
            }),
        }
    }

    fn pin(&self, message_id: String, text: &str) {
        self.emit(match self.client.add_memory("pinned", text) {
            Ok(memo) => HudUpdate::PinSaved { message_id, memo },
            Err(err) => HudUpdate::PinFailed {
                message_id,
                message: format!("고정하지 못했어요. {err}"),
            },
        });
    }

    fn refresh_memos(&self) {
        if let Ok(memos) = self.client.fetch_memory() {
            self.emit(HudUpdate::MergeMemos(memos));
        }
    }

    fn resync(&self) {
        if let Ok(snapshot) = self.client.fetch_snapshot() {
            self.restore(snapshot);
        }
    }

    fn restore(&self, snapshot: HudRunSnapshot) {
        if self.launching.load(Ordering::SeqCst) > 0 && !snapshot.is_live() {
            return;
        }
        let current = snapshot.controllable_run_id();
        if current.is_none()
            && let Some(run) = &snapshot.run
        {
            *lock(&self.ended_run_id) = Some(run.run_id.clone());
        }
        *lock(&self.run_id) = current;
        if !snapshot.is_live() {
            self.stand_down();
        }
        self.emit(HudUpdate::SyncRun(Box::new(snapshot)));
    }

    fn stand_down(&self) {
        self.shield.lower();
        self.desktop.overlay.hide();
        *lock(&self.pointer) = None;
    }

    fn is_replayed_ending(&self, event: &SessionEvent) -> bool {
        let SessionEvent::StatusChanged { status } = event else {
            return false;
        };
        if !ends_run(event) || lock(&self.run_id).as_ref() == Some(&status.run_id) {
            return false;
        }
        self.launching.load(Ordering::SeqCst) == 0
            || lock(&self.ended_run_id).as_ref() == Some(&status.run_id)
    }

    fn track(&self, event: &SessionEvent) {
        match event {
            SessionEvent::StatusChanged { status } if ends_run(event) => {
                *lock(&self.run_id) = None;
                *lock(&self.ended_run_id) = Some(status.run_id.clone());
            }
            SessionEvent::StatusChanged { status } => {
                *lock(&self.run_id) = Some(status.run_id.clone());
            }
            SessionEvent::Killed { .. } => *lock(&self.run_id) = None,
            _ => {}
        }
    }

    fn follow(&self, event: &SessionEvent) {
        if releases_shield(event) {
            self.shield.lower();
        }
        match event {
            SessionEvent::CommandPlanned { command, .. } => {
                let points = pointer_points(command);
                if let Some(points) = &points {
                    self.shield.raise_until(points, SHIELD_LIMIT);
                }
                if let Some(point) = points.and_then(|points| points.last().copied()) {
                    *lock(&self.pointer) = Some(point);
                }
                self.show_overlay(OverlayPhase::Acting, &describe_command(command));
            }
            SessionEvent::StatusChanged { status } => match status.state {
                RunState::Running => self.show_overlay(OverlayPhase::Thinking, "생각 중..."),
                RunState::NeedsConfirmation => {
                    self.show_overlay(OverlayPhase::Confirming, "확인 대기");
                }
                RunState::NeedsHumanInput => {
                    self.show_overlay(OverlayPhase::Confirming, "직접 입력 대기");
                }
                _ => self.stand_down(),
            },
            SessionEvent::Killed { .. } => self.stand_down(),
            _ => {}
        }
    }

    fn show_overlay(&self, phase: OverlayPhase, label: &str) {
        let pointer = *lock(&self.pointer);
        self.desktop.overlay.show_bot(
            *lock(&self.display),
            None,
            None,
            pointer,
            false,
            None,
            phase,
            format!("STARFALL · {label}"),
            0,
        );
    }
}

fn kept_draft(draft: Option<u64>) -> &'static str {
    if draft.is_some() {
        " 그린 표시는 남아 있으니 화면 주석을 다시 열어 보내 주세요."
    } else {
        ""
    }
}

fn on_link(shared: &Arc<CoreShared>, event: CoreLinkEvent) {
    match event {
        CoreLinkEvent::Connection(connection) => {
            shared.emit(HudUpdate::SetConnection(connection));
            match connection {
                HudConnection::Connected => {
                    if !shared.greeted.swap(true, Ordering::SeqCst) {
                        shared.say(CONNECTED);
                    }
                    let shared = Arc::clone(shared);
                    tokio::task::spawn_blocking(move || {
                        shared.refresh_memos();
                        if let Ok(report) = shared.client.fetch_doctor() {
                            *lock(&shared.engines) = Some(report);
                        }
                    });
                }
                HudConnection::AuthRequired => {
                    shared.stand_down();
                    shared.say(AUTH_REQUIRED);
                }
                HudConnection::Connecting | HudConnection::Reconnecting => shared.stand_down(),
            }
        }
        CoreLinkEvent::Snapshot(snapshot) => shared.restore(snapshot),
        CoreLinkEvent::Rejected(reason) => {
            let detail = if reason.is_empty() {
                "이미 끝난 요청일 수 있어요."
            } else {
                "권한이 없거나 이미 끝난 요청일 수 있어요."
            };
            shared.emit(HudUpdate::HandoffNotice {
                message: format!("Core가 응답을 받아들이지 않았어요. {detail}"),
            });
        }
        CoreLinkEvent::Session(event) => {
            if shared.is_replayed_ending(&event) {
                return;
            }
            shared.track(&event);
            shared.follow(&event);
            let changes_memos =
                ends_run(&event) || matches!(event, SessionEvent::CommandExecuted { .. });
            for update in hud_updates(event) {
                shared.emit(update);
            }
            if changes_memos {
                let shared = Arc::clone(shared);
                tokio::task::spawn_blocking(move || shared.refresh_memos());
            }
        }
    }
}

pub struct CoreHudController {
    rt: tokio::runtime::Runtime,
    displays: Vec<DisplayInfo>,
    shared: Arc<CoreShared>,
    incoming: Mutex<Option<UnboundedReceiver<String>>>,
}

impl CoreHudController {
    pub fn new(config: CoreLinkConfig) -> Result<(Arc<Self>, HudLaunchConfig)> {
        Self::build(
            config,
            Desktop {
                backend: sf_os::default_backend(),
                overlay: OverlayHandle::spawn(),
                activate: native::activate_app,
                quit: Box::new(|| {
                    let _ = slint::quit_event_loop();
                }),
            },
        )
    }

    fn build(config: CoreLinkConfig, desktop: Desktop) -> Result<(Arc<Self>, HudLaunchConfig)> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let displays = desktop.backend.displays().unwrap_or_default();
        let (display_bounds, layout) = display_layout(desktop.backend.as_ref());
        let (commands, incoming) = unbounded_channel();
        let launch = HudLaunchConfig {
            title: "Constellation Starfall HUD".to_string(),
            display_bounds,
            displays: layout,
            connection: Some(HudConnection::Connecting),
            setup_available: false,
            ..HudLaunchConfig::default()
        };
        let shared = Arc::new(CoreShared {
            client: CoreClient::new(config).on_display(core_display_id(&displays, display_bounds)),
            shield: HudShield::default(),
            emit: Mutex::new(None),
            commands,
            run_id: Mutex::new(None),
            ended_run_id: Mutex::new(None),
            launch_gate: Mutex::new(()),
            launching: AtomicUsize::new(0),
            generation: AtomicU64::new(0),
            engines: Mutex::new(None),
            display: Mutex::new(display_bounds),
            pointer: Mutex::new(None),
            greeted: AtomicBool::new(false),
            quit_requested: AtomicBool::new(false),
            quit_anyway: AtomicBool::new(false),
            desktop,
        });
        let controller = Arc::new(Self {
            rt,
            displays,
            shared,
            incoming: Mutex::new(Some(incoming)),
        });
        Ok((controller, launch))
    }

    pub fn attach_sender(&self, sender: HudEventSender) {
        self.shared.shield.attach(sender.clone());
        self.connect(Arc::new(move |update| {
            let _ = sender.send(update);
        }));
    }

    fn connect(&self, emit: Emit) {
        *lock(&self.shared.emit) = Some(emit);
        if let Some(incoming) = lock(&self.incoming).take() {
            let shared = Arc::clone(&self.shared);
            self.rt.spawn(async move {
                run_ws_loop(shared.client.clone(), incoming, |event| {
                    on_link(&shared, event);
                })
                .await;
            });
        }
    }

    fn background(&self, work: impl FnOnce(&CoreShared) + Send + 'static) {
        let shared = Arc::clone(&self.shared);
        self.rt.spawn_blocking(move || work(&shared));
    }

    fn job(&self, state: &HudState, text: String, marks: Vec<AnnotationMark>) -> Job {
        Job {
            text,
            marks,
            display: state.display_bounds,
            display_id: core_display_id(&self.displays, state.display_bounds),
            fast: state.fast_mode,
            draft: None,
            generation: self.shared.generation.load(Ordering::SeqCst),
        }
    }

    fn dispatch_launch(&self, job: Job) {
        self.shared.launching.fetch_add(1, Ordering::SeqCst);
        self.background(move |shared| {
            shared.hand_keyboard_back();
            shared.launch(job);
        });
    }

    fn dispatch_steer(&self, job: Job) {
        self.background(move |shared| {
            shared.hand_keyboard_back();
            shared.steer(job);
        });
    }

    fn dispatch_stop(&self, state: &mut HudState) {
        if state.begin_stop() {
            self.shared.generation.fetch_add(1, Ordering::SeqCst);
            self.background(CoreShared::stop);
        }
    }
}

fn core_display_id(displays: &[DisplayInfo], bounds: Rect) -> u32 {
    displays
        .iter()
        .skip(1)
        .find(|display| display_rect(display) == bounds)
        .map_or(CORE_PRIMARY_DISPLAY_ID, |display| display.id)
}

impl HudController for CoreHudController {
    fn on_action(&self, action: HudAction, state: &mut HudState) {
        *lock(&self.shared.display) = state.display_bounds;
        if !matches!(action, HudAction::ComposerGaze { .. }) {
            self.shared.quit_anyway.store(false, Ordering::SeqCst);
        }
        match action {
            HudAction::RunTask { ref task, .. } => {
                let task = task.clone();
                state.apply_local_action(&action);
                self.dispatch_launch(self.job(state, task, Vec::new()));
            }
            HudAction::Steer { ref text } => {
                let text = text.clone();
                state.apply_local_action(&action);
                self.dispatch_steer(self.job(state, text, Vec::new()));
            }
            HudAction::Stop => self.dispatch_stop(state),
            HudAction::ResumeRun => {
                if state.phase != HudRunPhase::Paused {
                    return;
                }
                state.apply_local_action(&action);
                self.shared.launching.fetch_add(1, Ordering::SeqCst);
                let generation = self.shared.generation.load(Ordering::SeqCst);
                self.background(move |shared| {
                    shared.hand_keyboard_back();
                    shared.resume(generation);
                });
            }
            HudAction::Confirm { id, allow } => {
                if state.begin_confirm(&id) {
                    self.background(move |shared| shared.confirm(id, allow));
                }
            }
            HudAction::ResumeHumanInput {
                request_id,
                completed,
            } => {
                if state.begin_handoff_answer(&request_id) {
                    self.background(move |shared| shared.answer_handoff(request_id, completed));
                }
            }
            HudAction::AddMemo { ref text, kind } => {
                let text = text.clone();
                state.apply_local_action(&action);
                self.background(move |shared| {
                    if let Err(err) = shared.client.add_memory(memo_kind_name(kind), &text) {
                        shared.say(format!("메모를 저장하지 못했어요. {err}"));
                    }
                });
            }
            HudAction::TogglePinBubble { ref id } => match pin_request(state, id) {
                Some(PinRequest::Create { message_id, text }) => {
                    if state.begin_pin(&message_id) {
                        self.background(move |shared| shared.pin(message_id, &text));
                    }
                }
                _ => state.apply_local_action(&action),
            },
            HudAction::OpenAnnotate => {
                state.apply_local_action(&action);
                state.apply_update(HudUpdate::EnterAnnotate(HudFrame::live_backdrop(
                    state.display_bounds,
                )));
            }
            HudAction::SendAnnotation { marks, note } => {
                if !annotation_has_content(&marks, &note) {
                    return;
                }
                let steering = state.phase.is_active();
                let draft = state.stash_annotation(&marks, &note);
                let prompt = format_annotation_prompt(&marks, &note, state.display_bounds);
                state.apply_local_action(&HudAction::SendAnnotation {
                    marks: marks.clone(),
                    note,
                });
                let job = Job {
                    draft: Some(draft),
                    ..self.job(state, prompt, marks)
                };
                if steering {
                    self.dispatch_steer(job);
                } else {
                    self.dispatch_launch(job);
                }
            }
            HudAction::ComposerGaze { target } => {
                composer_gaze(&self.shared.desktop.overlay, state, target);
            }
            HudAction::ToggleBubbles
            | HudAction::DismissBubble { .. }
            | HudAction::DismissAllBubbles
            | HudAction::ToggleTheme => state.apply_local_action(&action),
            HudAction::OpenOnboarding | HudAction::Onboarding { .. } => {}
        }
    }

    fn may_quit(&self, state: &mut HudState) -> bool {
        if !state.phase.is_active() || self.shared.quit_anyway.load(Ordering::SeqCst) {
            return true;
        }
        self.shared.quit_requested.store(true, Ordering::SeqCst);
        self.dispatch_stop(state);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    const WAIT: Duration = Duration::from_secs(10);

    type Calls = Arc<Mutex<Vec<(String, Value)>>>;

    struct Rig {
        controller: Arc<CoreHudController>,
        state: HudState,
        updates: mpsc::Receiver<HudUpdate>,
        quits: Arc<AtomicUsize>,
        calls: Calls,
    }

    impl Rig {
        fn new(answer: impl Fn(&str, &Value) -> (u16, Value) + Send + Sync + 'static) -> Self {
            let (url, calls) = serve(answer);
            let quits = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&quits);
            let (controller, launch) = CoreHudController::build(
                CoreLinkConfig::new(url, None, Some("kiwi".into())).unwrap(),
                Desktop {
                    backend: Arc::new(sf_os::MockOsBackend::new()),
                    overlay: OverlayHandle::noop(),
                    activate: |_| false,
                    quit: Box::new(move || {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }),
                },
            )
            .unwrap();
            assert_eq!(launch.connection, Some(HudConnection::Connecting));
            assert!(launch.initial_messages.is_empty());
            assert!(calls.lock().unwrap().is_empty(), "opening never calls Core");
            let (sent, updates) = mpsc::channel();
            *lock(&controller.shared.emit) = Some(Arc::new(move |update| {
                let _ = sent.send(update);
            }));
            Self {
                controller,
                state: HudState::from_config(&launch),
                updates,
                quits,
                calls,
            }
        }

        fn act(&mut self, action: HudAction) {
            self.controller.on_action(action, &mut self.state);
        }

        fn running(&mut self) {
            *lock(&self.controller.shared.run_id) = Some("run-1".into());
            self.state.phase = HudRunPhase::Acting;
        }

        fn apply_until(&mut self, wanted: impl Fn(&HudUpdate) -> bool) {
            loop {
                let update = self.updates.recv_timeout(WAIT).expect("an update arrives");
                let found = wanted(&update);
                self.state.apply_update(update);
                if found {
                    return;
                }
            }
        }

        fn posted(&self, path: &str) -> Vec<Value> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|(line, _)| line == &format!("POST /v1/starfall/{path}"))
                .map(|(_, body)| body.clone())
                .collect()
        }
    }

    fn serve(
        answer: impl Fn(&str, &Value) -> (u16, Value) + Send + Sync + 'static,
    ) -> (String, Calls) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let calls = Calls::default();
        let seen = Arc::clone(&calls);
        let answer = Arc::new(answer);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let seen = Arc::clone(&seen);
                let answer = Arc::clone(&answer);
                std::thread::spawn(move || {
                    let mut head = Vec::new();
                    let mut byte = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") {
                        if stream.read(&mut byte).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(byte[0]);
                    }
                    let head = String::from_utf8_lossy(&head).to_string();
                    let length = head
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                        .map_or(0, |(_, value)| value.trim().parse().unwrap());
                    let mut body = vec![0u8; length];
                    stream.read_exact(&mut body).unwrap();
                    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let line = head.lines().next().unwrap().replace(" HTTP/1.1", "");
                    seen.lock().unwrap().push((line.clone(), body.clone()));
                    let (status, reply) = answer(&line, &body);
                    let reply = reply.to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} Status\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                });
            }
        });
        (url, calls)
    }

    fn run_json(run_id: &str, state: &str) -> Value {
        json!({
            "run_id": run_id, "state": state, "mode": "drive", "engine": "aether",
            "turn": 1, "commands_executed": 0, "tokens_used": 0, "tokens_saved": 0,
            "summary": "",
        })
    }

    fn status_event(run_id: &str, state: &str) -> CoreLinkEvent {
        CoreLinkEvent::Session(SessionEvent::StatusChanged {
            status: serde_json::from_value(run_json(run_id, state)).unwrap(),
        })
    }

    fn is_message(update: &HudUpdate) -> bool {
        matches!(update, HudUpdate::PushMessage(_))
    }

    #[test]
    fn a_failed_stop_brings_the_running_state_back() {
        let mut rig = Rig::new(|_, _| (500, json!({"error": "boom"})));
        rig.running();
        rig.act(HudAction::Stop);
        assert_eq!(rig.state.phase, HudRunPhase::Stopping);
        assert!(rig.state.messages.is_empty(), "nothing is claimed yet");
        rig.apply_until(|update| matches!(update, HudUpdate::StopFailed { .. }));
        assert_eq!(rig.state.phase, HudRunPhase::Acting);
        assert!(rig.state.messages[0].text.contains("중지하지 못했어요"));
    }

    #[test]
    fn a_stop_core_did_not_perform_is_checked_against_its_status() {
        let mut rig = Rig::new(|line, _| {
            if line.ends_with("/stop") {
                (200, json!({"ok": true, "stopped": false}))
            } else {
                (200, json!({"run": run_json("run-1", "running")}))
            }
        });
        rig.running();
        rig.act(HudAction::Stop);
        rig.apply_until(|update| matches!(update, HudUpdate::StopFailed { .. }));
        assert_eq!(rig.state.phase, HudRunPhase::Acting);
    }

    #[test]
    fn a_stop_cancels_a_launch_that_has_not_left_yet() {
        let mut rig = Rig::new(|line, _| {
            if line.ends_with("/stop") {
                (200, json!({"ok": true, "stopped": false}))
            } else {
                (200, json!({"run": null}))
            }
        });
        let shared = Arc::clone(&rig.controller.shared);
        let gate = lock(&shared.launch_gate);
        rig.act(HudAction::RunTask {
            task: "잘못 보냄".into(),
            fast: false,
        });
        rig.act(HudAction::Stop);
        drop(gate);
        rig.apply_until(|update| *update == HudUpdate::StopConfirmed);
        assert_eq!(rig.state.phase, HudRunPhase::Idle);
        while shared.launching.load(Ordering::SeqCst) > 0 {
            std::thread::yield_now();
        }
        assert!(rig.posted("run").is_empty());
    }

    #[test]
    fn a_failed_steer_names_the_run_and_leaves_it_running() {
        let mut rig = Rig::new(|_, _| (409, json!({"error": "Run cannot be steered"})));
        rig.running();
        rig.act(HudAction::Steer {
            text: "그건 하지 마".into(),
        });
        rig.apply_until(is_message);
        assert_eq!(rig.state.phase, HudRunPhase::Acting);
        assert_eq!(rig.posted("run")[0]["run_id"], "run-1");
    }

    #[test]
    fn a_failed_annotation_keeps_the_drawing_for_the_next_try() {
        let mut rig = Rig::new(|line, _| {
            if line.ends_with("/run") {
                (503, json!({"error": "busy"}))
            } else {
                (200, json!({}))
            }
        });
        rig.state.fast_mode = false;
        rig.act(HudAction::OpenAnnotate);
        assert_eq!(rig.state.surface, sf_hud::state::HudSurfaceMode::Annotate);
        rig.act(HudAction::SendAnnotation {
            marks: Vec::new(),
            note: "  ".into(),
        });
        assert_eq!(rig.state.surface, sf_hud::state::HudSurfaceMode::Annotate);

        let marks = vec![AnnotationMark::point(1, 0.5, 0.5, "여기")];
        rig.act(HudAction::SendAnnotation {
            marks: marks.clone(),
            note: "눌러 줘".into(),
        });
        rig.apply_until(is_message);
        assert_eq!(rig.state.phase, HudRunPhase::Error);
        let sent = rig.posted("run");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["deliver_to_chat"], false);
        assert_eq!(sent[0]["marks"].as_array().unwrap().len(), 1);
        assert!(
            !rig.calls
                .lock()
                .unwrap()
                .iter()
                .any(|(line, _)| line.contains("annotate"))
        );

        rig.act(HudAction::OpenAnnotate);
        assert_eq!(rig.state.annotation.marks, marks);
        assert_eq!(rig.state.annotation.summary_note, "눌러 줘");
    }

    #[test]
    fn a_confirmation_is_sent_once_and_stays_until_core_accepts() {
        let mut rig = Rig::new(|_, _| (500, json!({"error": "boom"})));
        rig.state.apply_update(HudUpdate::SetConfirmation(Some(
            sf_hud::state::HudConfirmation {
                id: "cf-1".into(),
                title: String::new(),
                detail: String::new(),
                risk_label: String::new(),
            },
        )));
        for _ in 0..2 {
            rig.act(HudAction::Confirm {
                id: "cf-1".into(),
                allow: true,
            });
        }
        rig.apply_until(|update| matches!(update, HudUpdate::ConfirmFailed { .. }));
        assert!(rig.state.confirmation.is_some());
        assert!(!rig.state.confirm_notice.is_empty());
        assert_eq!(rig.posted("sessions/bot-kiwi/confirm").len(), 1);
    }

    #[test]
    fn a_handoff_answer_falls_back_to_the_socket_and_keeps_its_card() {
        let mut rig = Rig::new(|_, _| (404, json!({"error": "Not found"})));
        rig.state
            .apply_update(HudUpdate::SetHandoff(Some(sf_hud::state::HudHandoff {
                request_id: "human-1".into(),
                prompt: "로그인".into(),
            })));
        rig.act(HudAction::ResumeHumanInput {
            request_id: "human-1".into(),
            completed: true,
        });
        rig.apply_until(|update| matches!(update, HudUpdate::HandoffNotice { .. }));
        assert!(rig.state.handoff.is_some());
        assert_eq!(rig.posted("sessions/bot-kiwi/human-input").len(), 1);
        let queued = lock(&rig.controller.incoming)
            .as_mut()
            .unwrap()
            .try_recv()
            .unwrap();
        assert!(queued.contains("human-1"));
    }

    #[test]
    fn a_pin_is_saved_before_the_message_moves() {
        let mut rig = Rig::new(|_, body| {
            if body["text"] == "거절" {
                (400, json!({"error": "refused"}))
            } else {
                let entry = json!({
                    "id": "m1", "kind": "pinned", "text": body["text"], "author": "owner",
                });
                (200, json!({"entry": entry}))
            }
        });
        for text in ["거절", "기억"] {
            rig.state
                .apply_update(HudUpdate::PushMessage(HudChatMessage::assistant(text)));
        }
        let ids: Vec<String> = rig.state.messages.iter().map(|m| m.id.clone()).collect();
        rig.act(HudAction::TogglePinBubble { id: ids[0].clone() });
        rig.apply_until(|update| matches!(update, HudUpdate::PinFailed { .. }));
        assert!(rig.state.messages.iter().any(|m| m.id == ids[0]));

        rig.act(HudAction::TogglePinBubble { id: ids[1].clone() });
        assert!(rig.state.messages.iter().any(|m| m.id == ids[1]));
        rig.apply_until(|update| matches!(update, HudUpdate::PinSaved { .. }));
        assert!(!rig.state.messages.iter().any(|m| m.id == ids[1]));
        assert_eq!(rig.state.memos[0].id, "m1");
    }

    #[test]
    fn quitting_stops_the_run_first_and_a_second_try_leaves_it() {
        let mut idle = Rig::new(|_, _| (500, json!({})));
        assert!(idle.controller.may_quit(&mut idle.state));

        let mut rig = Rig::new(|_, _| (200, json!({"ok": true, "stopped": true})));
        rig.running();
        assert!(!rig.controller.may_quit(&mut rig.state));
        rig.apply_until(|update| *update == HudUpdate::StopConfirmed);
        let shared = Arc::clone(&rig.controller.shared);
        drop(rig.controller);
        assert_eq!(Arc::strong_count(&shared), 1);
        assert_eq!(rig.quits.load(Ordering::SeqCst), 1);

        let mut stuck = Rig::new(|_, _| (500, json!({"error": "boom"})));
        stuck.running();
        assert!(!stuck.controller.may_quit(&mut stuck.state));
        stuck.apply_until(|update| matches!(update, HudUpdate::StopFailed { .. }));
        assert_eq!(stuck.quits.load(Ordering::SeqCst), 0);
        assert!(stuck.controller.may_quit(&mut stuck.state));
    }

    #[test]
    fn a_paused_run_resumes_by_id_and_an_old_ending_is_not_replayed() {
        let mut rig = Rig::new(|_, _| (200, run_json("run-1", "running")));
        let shared = Arc::clone(&rig.controller.shared);
        on_link(&shared, status_event("run-0", "done"));
        assert!(rig.updates.try_recv().is_err());

        on_link(&shared, status_event("run-1", "paused"));
        rig.apply_until(|update| matches!(update, HudUpdate::SetPhase { .. }));
        assert_eq!(rig.state.phase, HudRunPhase::Paused);
        rig.act(HudAction::ResumeRun);
        assert!(rig.state.phase.is_active());
        while shared.launching.load(Ordering::SeqCst) > 0 {
            std::thread::yield_now();
        }
        assert_eq!(
            rig.posted("sessions/bot-kiwi/resume"),
            [json!({"run_id": "run-1"})]
        );
    }

    #[test]
    fn mouse_commands_raise_the_shield_and_typing_alone_does_not() {
        let click = ActionCommand::DoubleClick { x: 3, y: 4 };
        assert_eq!(pointer_points(&click), Some(vec![Point { x: 3, y: 4 }]));
        let unknown = ActionCommand::FocusTarget {
            target: "저장".into(),
        };
        assert_eq!(pointer_points(&unknown), Some(Vec::new()));
        let typed = ActionCommand::Type { text: "a".into() };
        assert_eq!(pointer_points(&typed), None);
        assert!(releases_shield(&SessionEvent::Killed {
            reason: String::new()
        }));
    }

    #[test]
    fn only_extra_monitors_are_named_to_core() {
        let main = DisplayInfo {
            id: 1,
            ..DisplayInfo::default()
        };
        let side = DisplayInfo {
            id: 7,
            origin_x: 5000,
            ..DisplayInfo::default()
        };
        let displays = [main, side];
        assert_eq!(
            core_display_id(&displays, display_rect(&displays[0])),
            CORE_PRIMARY_DISPLAY_ID
        );
        assert_eq!(core_display_id(&displays, display_rect(&displays[1])), 7);
    }
}
