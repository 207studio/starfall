use crate::{
    ABSOLUTE_MAX_TURNS, AuthError, ConfirmBroker, HostAuthPolicy, HostAuthorizer,
    HumanInputBroker, PendingHumanInput, Principal, RunIntent, StarfallBrain,
    brain::CheckpointError, classify_task_complexity, intent::Steering,
};
use anyhow::Result;
use axum::{
    Extension, Json, Router,
    extract::{
        Query, Request, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sf_protocol::{
    DoctorReport, InputMode, Rect, RunCheckpoint, SessionEvent, StepProfile, TaskRunRequest,
    TaskRunStatus,
};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};
use tokio::sync::{Mutex, broadcast, watch};
use tower_http::services::{ServeDir, ServeFile};

const RUN_HISTORY_LIMIT: usize = 64;

struct RunEntry {
    owner: Principal,
    key: Option<String>,
    status: watch::Receiver<TaskRunStatus>,
    steering: tokio::sync::mpsc::Sender<Steering>,
}

impl RunEntry {
    fn active(&self) -> bool {
        self.status.has_changed().is_ok()
    }
}

#[derive(Default)]
struct RunHistory {
    entries: VecDeque<RunEntry>,
    closed: bool,
}

pub struct RuntimeState {
    runs: StdMutex<RunHistory>,
    active_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub brain: Arc<StarfallBrain>,
    pub confirmations: ConfirmBroker,
    pub human_inputs: HumanInputBroker,
    mode: StdMutex<InputMode>,
}

impl RuntimeState {
    pub fn new(brain: impl Into<Arc<StarfallBrain>>) -> Self {
        let brain = brain.into();
        Self {
            human_inputs: brain.human_inputs().clone(),
            runs: StdMutex::default(),
            active_task: Mutex::default(),
            mode: StdMutex::new(brain.config.mode),
            brain,
            confirmations: ConfirmBroker::new(),
        }
    }

    pub fn mode(&self) -> InputMode {
        *self.mode.lock().unwrap()
    }

    pub fn active_cli_processes(&self) -> usize {
        self.brain.active_cli_processes()
    }

    pub fn is_closed(&self) -> bool {
        self.runs.lock().unwrap().closed
    }

    pub async fn shutdown(&self) -> Result<()> {
        self.shutdown_within(Duration::from_secs(2)).await
    }

    pub(crate) async fn shutdown_within(&self, wait: Duration) -> Result<()> {
        let mut active = self.active_task.lock().await;
        self.runs.lock().unwrap().closed = true;
        let stopped = self.brain.stop();
        let joined = if let Some(task) = active.as_mut() {
            match tokio::time::timeout(wait, &mut *task).await {
                Ok(result) => result,
                Err(_) => {
                    task.abort();
                    task.await
                }
            }
        } else {
            Ok(())
        };
        active.take();
        self.confirmations.cancel_all();
        if let Err(error) = joined
            && !error.is_cancelled()
        {
            return Err(error.into());
        }
        stopped
    }

    pub fn set_mode(&self, mode: InputMode) -> Value {
        *self.mode.lock().unwrap() = mode;
        json!({"ok": true, "mode": mode})
    }

    pub fn observation(&self, input: ObserveInput) -> Result<Value> {
        let (tree, packet, text) = self
            .brain
            .observe(input.target_app.as_deref(), input.force_vision)?;
        Ok(json!({
            "snapshot": {"app_name": tree.app_name, "app_pid": tree.app_pid, "window_title": tree.window_title,
                "seq": tree.seq, "hash": tree.hash, "node_count": tree.nodes.len()},
            "packet": packet, "text": text
        }))
    }

    pub fn latest_status(&self) -> Option<TaskRunStatus> {
        self.runs
            .lock()
            .unwrap()
            .entries
            .front()
            .map(|entry| entry.status.borrow().clone())
    }

    fn check_start_preflight(
        history: &RunHistory,
        owner: &Principal,
        key: Option<&str>,
    ) -> StartPreflight {
        if history.closed {
            return StartPreflight::Closed;
        }
        let runs = &history.entries;
        let matches_key = |entry: &RunEntry| {
            key.is_some() && entry.key.as_deref() == key && entry.owner.same_owner(owner)
        };
        if let Some(active) = runs.front().filter(|entry| entry.active()) {
            if !matches_key(active) {
                return StartPreflight::ActiveConflict;
            }
            return StartPreflight::IdempotentReplay(active.status.borrow().clone());
        }
        if let Some(entry) = runs.iter().find(|entry| matches_key(entry)) {
            return StartPreflight::IdempotentReplay(entry.status.borrow().clone());
        }
        StartPreflight::Ready
    }

    pub fn preflight_start(&self, owner: &Principal, key: Option<&str>) -> StartPreflight {
        let history = self.runs.lock().unwrap();
        Self::check_start_preflight(&history, owner, key)
    }

    pub async fn start_run(
        &self,
        owner: Principal,
        key: Option<&str>,
        input: RunInput,
    ) -> Result<TaskRunStatus, (StatusCode, Json<Value>)> {
        self.start_run_with_parent_owner(owner, None, key, input)
            .await
    }

    pub async fn start_run_with_parent_owner(
        &self,
        owner: Principal,
        checkpoint_owner: Option<Principal>,
        key: Option<&str>,
        input: RunInput,
    ) -> Result<TaskRunStatus, (StatusCode, Json<Value>)> {
        let mut active_task = self.active_task.lock().await;
        let mut history = self.runs.lock().unwrap();
        match Self::check_start_preflight(&history, &owner, key) {
            StartPreflight::Closed => {
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"error":"Runtime is shutting down"})),
                ));
            }
            StartPreflight::ActiveConflict => {
                return Err((
                    StatusCode::CONFLICT,
                    Json(json!({"error":"Another task is already running"})),
                ));
            }
            StartPreflight::IdempotentReplay(status) => {
                return Ok(status);
            }
            StartPreflight::Ready => {}
        }
        let runs = &mut history.entries;
        let intent = input.intent();
        let run = self
            .brain
            .prepare_with_parent_owner(
                input.resolve(self),
                None,
                owner.clone(),
                checkpoint_owner,
                intent,
            )
            .map_err(|e| {
                if let Some(err) = e.downcast_ref::<CheckpointError>() {
                    return match err {
                        CheckpointError::NotFound => (
                            StatusCode::NOT_FOUND,
                            Json(json!({"error":"No matching checkpoint to resume"})),
                        ),
                        CheckpointError::Forbidden => denied(),
                        CheckpointError::AlreadyCompleted => (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error":"Completed run cannot be resumed"})),
                        ),
                    };
                }
                let code = if e.is::<tokio::sync::TryLockError>() {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::BAD_REQUEST
                };
                (code, Json(json!({"error": e.to_string()})))
            })?;
        let status = run.status.clone();
        runs.push_front(RunEntry {
            owner,
            key: key.map(str::to_owned),
            status: run.progress.subscribe(),
            steering: run.steering.clone(),
        });
        runs.truncate(RUN_HISTORY_LIMIT);
        let brain = self.brain.clone();
        let confirmations = self.confirmations.clone();
        *active_task = Some(tokio::spawn(async move {
            brain.run(run, Some(confirmations)).await;
        }));
        Ok(status)
    }

    pub async fn stop_run(&self, caller: &Principal) -> Result<Value, (StatusCode, Json<Value>)> {
        self.stop_run_controlled(caller, false).await
    }

    pub async fn stop_run_controlled(
        &self,
        caller: &Principal,
        allow_supervisor: bool,
    ) -> Result<Value, (StatusCode, Json<Value>)> {
        let pending = {
            let runs = self.runs.lock().unwrap();
            let allowed = |entry: &RunEntry| {
                entry.owner.same_owner(caller)
                    || (allow_supervisor && entry.owner.workspace_id == caller.workspace_id)
            };
            let active = runs.entries.front().filter(|entry| entry.active());
            if let Some(entry) = active {
                if !allowed(entry) {
                    return Err(denied());
                }
                self.brain.stop().map_err(error)?;
                Some(entry.status.clone())
            } else {
                if runs.entries.front().is_some_and(|entry| !allowed(entry)) {
                    return Err(denied());
                }
                None
            }
        };
        if let Some(mut progress) = pending {
            while progress.changed().await.is_ok() {}
        }
        Ok(json!({"ok": true}))
    }

    pub async fn pause_run(&self, caller: &Principal) -> Result<Value, (StatusCode, Json<Value>)> {
        self.pause_run_controlled(caller, false).await
    }

    pub async fn pause_run_controlled(
        &self,
        caller: &Principal,
        allow_supervisor: bool,
    ) -> Result<Value, (StatusCode, Json<Value>)> {
        let (pending, active_owner) = {
            let runs = self.runs.lock().unwrap();
            if runs.closed {
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"error":"Runtime is shutting down"})),
                ));
            }
            let Some(active) = runs.entries.front().filter(|entry| entry.active()) else {
                return Err((
                    StatusCode::CONFLICT,
                    Json(json!({"error":"No active task to pause"})),
                ));
            };
            let allowed = active.owner.same_owner(caller)
                || (allow_supervisor && active.owner.workspace_id == caller.workspace_id);
            if !allowed {
                return Err(denied());
            }
            let watcher = active.status.clone();
            let active_owner = active.owner.clone();
            self.brain.pause().map_err(error)?;
            (watcher, active_owner)
        };
        let mut progress = pending;
        while progress.changed().await.is_ok() {}
        let status = progress.borrow().clone();
        let checkpoint = if status.resumable == Some(true) {
            self.brain.checkpoint_for(&status.run_id, &active_owner)
        } else {
            None
        };
        Ok(json!({
            "ok": true,
            "status": status,
            "checkpoint": checkpoint,
        }))
    }

    pub async fn resume_run(
        &self,
        owner: Principal,
        input: ResumeInput,
    ) -> Result<TaskRunStatus, (StatusCode, Json<Value>)> {
        {
            let runs = self.runs.lock().unwrap();
            if runs.closed {
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"error":"Runtime is shutting down"})),
                ));
            }
            if runs.entries.front().is_some_and(|entry| entry.active()) {
                return Err((
                    StatusCode::CONFLICT,
                    Json(json!({"error":"Another task is already running"})),
                ));
            }
        }
        let cp = self
            .brain
            .lookup_checkpoint(input.run_id.as_deref(), &owner)
            .map_err(|err| match err {
                CheckpointError::NotFound => (
                    StatusCode::NOT_FOUND,
                    Json(json!({"error":"No matching checkpoint to resume"})),
                ),
                CheckpointError::Forbidden => denied(),
                CheckpointError::AlreadyCompleted => (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":"Completed run cannot be resumed"})),
                ),
            })?;
        self.resume_run_from(owner.clone(), owner, cp, input).await
    }

    pub async fn resume_run_from(
        &self,
        owner: Principal,
        checkpoint_owner: Principal,
        cp: RunCheckpoint,
        input: ResumeInput,
    ) -> Result<TaskRunStatus, (StatusCode, Json<Value>)> {
        let extra = input
            .extra_turns
            .unwrap_or(self.brain.config.extension_step)
            .clamp(1, ABSOLUTE_MAX_TURNS);
        let hard_cap = input
            .max_turns_hard
            .unwrap_or_else(|| extra.max(cp.hard_max_turns))
            .clamp(extra, ABSOLUTE_MAX_TURNS);
        let run_input = RunInput {
            task: cp.task,
            mode: Some(input.mode.unwrap_or(cp.mode)),
            engine: Some(cp.engine),
            model: cp.model,
            target_app: cp.target_app,
            max_turns: Some(extra),
            max_turns_hard: Some(hard_cap),
            max_context_tokens: Some(input.max_context_tokens.unwrap_or(cp.max_context_tokens)),
            stagnation_limit: input.stagnation_limit,
            resume_run_id: Some(cp.run_id),
            computer_id: None,
            step_profile: None,
            ..Default::default()
        };
        self.start_run_with_parent_owner(owner, Some(checkpoint_owner), None, run_input)
            .await
    }

    pub fn latest_checkpoint(&self, caller: &Principal) -> Option<RunCheckpoint> {
        self.brain.latest_checkpoint(caller)
    }

    pub fn pending_confirmation(&self) -> Option<crate::PendingConfirmation> {
        self.confirmations.pending()
    }

    pub fn pending_human_input(&self) -> Option<PendingHumanInput> {
        self.human_inputs.pending()
    }

    pub fn resume_human_input(&self, caller: &Principal, request_id: &str, completed: bool) -> bool {
        self.resume_human_input_controlled(caller, false, request_id, completed)
    }

    pub fn resume_human_input_controlled(
        &self,
        caller: &Principal,
        allow_supervisor: bool,
        request_id: &str,
        completed: bool,
    ) -> bool {
        if !caller.can_approve {
            return false;
        }
        let runs = self.runs.lock().unwrap();
        runs.entries.front().is_some_and(|entry| {
            entry.active()
                && (entry.owner.same_owner(caller)
                    || (allow_supervisor && entry.owner.workspace_id == caller.workspace_id))
        }) && self.human_inputs.resolve(request_id, completed)
    }

    fn snapshot_events(&self, caller: &Principal, allow_supervisor: bool) -> Vec<SessionEvent> {
        let runs = self.runs.lock().unwrap();
        let Some(entry) = runs.entries.front() else {
            return Vec::new();
        };
        let status = entry.status.borrow().clone();
        let run_id = status.run_id.clone();
        let mut events = vec![SessionEvent::StatusChanged { status }];
        if entry.active() {
            events.extend(self.confirmations.pending_event());
            events.extend(self.human_inputs.pending_event(&run_id));
        }
        events.retain(|event| event_visible(caller, allow_supervisor, Some(&entry.owner), event));
        events
    }

    pub fn steer(&self, run_id: &str, note: &str) -> bool {
        self.steer_with_intent(run_id, note, Vec::new(), Vec::new())
    }

    pub fn steer_with_intent(
        &self,
        run_id: &str,
        note: &str,
        targets: Vec<String>,
        regions: Vec<Rect>,
    ) -> bool {
        let history = self.runs.lock().unwrap();
        let note = note.trim();
        !history.closed
            && !note.is_empty()
            && !self.brain.is_interrupted()
            && history.entries.front().is_some_and(|entry| {
                let status = entry.status.borrow();
                status.run_id == run_id
                    && status.engine != "local"
                    && entry
                        .steering
                        .try_send(Steering {
                            note: note.to_owned(),
                            targets,
                            regions,
                        })
                        .is_ok()
            })
    }

    pub fn confirm_for(&self, caller: &Principal, id: &str, allow: bool) -> bool {
        self.confirm_controlled(caller, false, id, allow)
    }

    pub fn confirm_controlled(
        &self,
        caller: &Principal,
        allow_supervisor: bool,
        id: &str,
        allow: bool,
    ) -> bool {
        if !caller.can_approve {
            return false;
        }
        let runs = self.runs.lock().unwrap();
        if !runs.entries.front().is_some_and(|entry| {
            entry.active()
                && (entry.owner.same_owner(caller)
                    || (allow_supervisor && entry.owner.workspace_id == caller.workspace_id))
        }) {
            return false;
        }
        self.confirmations.confirm_checked(id, allow)
    }

    pub fn upgrade_ws_with<F>(
        self: Arc<Self>,
        caller: Principal,
        can_approve: F,
        upgrade: WebSocketUpgrade,
    ) -> Response
    where
        F: Fn(&Principal) -> bool + Send + Sync + 'static,
    {
        self.upgrade_ws_controlled(caller, false, can_approve, upgrade)
    }

    pub fn upgrade_ws_controlled<F>(
        self: Arc<Self>,
        caller: Principal,
        allow_supervisor: bool,
        can_approve: F,
        upgrade: WebSocketUpgrade,
    ) -> Response
    where
        F: Fn(&Principal) -> bool + Send + Sync + 'static,
    {
        let events = self.brain.subscribe_scoped();
        upgrade
            .max_message_size(4096)
            .on_upgrade(move |socket| {
                stream(socket, events, self, caller, allow_supervisor, can_approve)
            })
    }
}

impl Drop for RuntimeState {
    fn drop(&mut self) {
        if let Some(task) = self.active_task.get_mut().take() {
            task.abort();
        }
        let _ = self.brain.stop();
    }
}

#[derive(Clone, Debug)]
pub enum StartPreflight {
    Closed,
    ActiveConflict,
    IdempotentReplay(TaskRunStatus),
    Ready,
}

#[derive(Deserialize)]
pub struct ObserveInput {
    pub target_app: Option<String>,
    #[serde(default)]
    pub force_vision: bool,
}

#[derive(Deserialize)]
pub struct ModeInput {
    pub mode: InputMode,
}

#[derive(Default, Deserialize)]
pub struct RunInput {
    pub task: String,
    pub mode: Option<InputMode>,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub target_app: Option<String>,
    pub max_turns: Option<u32>,
    #[serde(default)]
    pub max_turns_hard: Option<u32>,
    #[serde(default)]
    pub max_context_tokens: Option<usize>,
    #[serde(default)]
    pub stagnation_limit: Option<u32>,
    #[serde(default)]
    pub resume_run_id: Option<String>,
    #[serde(default)]
    pub computer_id: Option<String>,
    #[serde(default)]
    pub step_profile: Option<StepProfile>,
    #[serde(default)]
    pub annotated_targets: Vec<String>,
    #[serde(default)]
    pub annotated_regions: Vec<Rect>,
    #[serde(default)]
    pub user_instruction: Option<String>,
    #[serde(default)]
    pub bot_authored: bool,
    #[serde(default)]
    pub human_message_at_ms: Option<i64>,
}

impl RunInput {
    fn intent(&self) -> RunIntent {
        RunIntent {
            user_instruction: self.user_instruction.clone(),
            bot_authored: self.bot_authored,
            human_message_at_ms: self.human_message_at_ms,
            annotated_targets: self.annotated_targets.clone(),
            annotated_regions: self.annotated_regions.clone(),
        }
    }

    pub fn resolve(self, state: &RuntimeState) -> TaskRunRequest {
        let (max_turns, max_turns_hard) = match (self.max_turns, self.max_turns_hard) {
            (None, None) => {
                let hard = state.brain.config.hard_max_turns;
                let initial = classify_task_complexity(&self.task)
                    .initial_turns()
                    .min(hard);
                (initial, Some(hard))
            }
            (Some(n), None) => (n, None),
            (Some(n), Some(h)) => (n.min(h), Some(h)),
            (None, Some(h)) => {
                let initial = classify_task_complexity(&self.task)
                    .initial_turns()
                    .min(h);
                (initial, Some(h))
            }
        };
        TaskRunRequest {
            task: self.task,
            mode: self.mode.unwrap_or_else(|| state.mode()),
            engine: self.engine,
            model: self.model,
            target_app: self.target_app,
            max_turns,
            max_turns_hard,
            max_context_tokens: self.max_context_tokens,
            stagnation_limit: self.stagnation_limit,
            resume_run_id: self.resume_run_id,
            computer_id: self.computer_id,
            step_profile: self.step_profile,
            annotated_targets: self.annotated_targets,
            annotated_regions: self.annotated_regions,
        }
    }
}

#[derive(Default, Deserialize)]
pub struct ResumeInput {
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub extra_turns: Option<u32>,
    #[serde(default)]
    pub max_turns_hard: Option<u32>,
    #[serde(default)]
    pub max_context_tokens: Option<usize>,
    #[serde(default)]
    pub stagnation_limit: Option<u32>,
    #[serde(default)]
    pub mode: Option<InputMode>,
}

type ApiError = (StatusCode, Json<Value>);

fn error(e: impl ToString) -> ApiError {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error":e.to_string()})),
    )
}

async fn doctor(State(state): State<Arc<RuntimeState>>) -> Result<Json<DoctorReport>, ApiError> {
    tokio::task::spawn_blocking(move || Json(state.brain.doctor_report()))
        .await
        .map_err(error)
}

async fn observe(
    State(state): State<Arc<RuntimeState>>,
    Query(input): Query<ObserveInput>,
) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || state.observation(input))
        .await
        .map_err(error)?
        .map(Json)
        .map_err(error)
}

fn denied() -> ApiError {
    (
        StatusCode::FORBIDDEN,
        Json(json!({"error":"Permission denied"})),
    )
}

async fn run(
    State(state): State<Arc<RuntimeState>>,
    Extension(owner): Extension<Principal>,
    headers: HeaderMap,
    Json(input): Json<RunInput>,
) -> Result<Json<TaskRunStatus>, ApiError> {
    let key = headers
        .get("idempotency-key")
        .map(|key| {
            key.to_str()
                .ok()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error":"Invalid Idempotency-Key"})),
                    )
                })
        })
        .transpose()?;
    state.start_run(owner, key, input).await.map(Json)
}

async fn stop(
    State(state): State<Arc<RuntimeState>>,
    Extension(caller): Extension<Principal>,
) -> Result<Json<Value>, ApiError> {
    state.stop_run(&caller).await.map(Json)
}

async fn pause(
    State(state): State<Arc<RuntimeState>>,
    Extension(caller): Extension<Principal>,
) -> Result<Json<Value>, ApiError> {
    state.pause_run(&caller).await.map(Json)
}

async fn resume(
    State(state): State<Arc<RuntimeState>>,
    Extension(owner): Extension<Principal>,
    body: Option<Json<ResumeInput>>,
) -> Result<Json<TaskRunStatus>, ApiError> {
    let input = body.map(|Json(v)| v).unwrap_or_default();
    state.resume_run(owner, input).await.map(Json)
}

async fn mode(State(state): State<Arc<RuntimeState>>, Json(input): Json<ModeInput>) -> Json<Value> {
    Json(state.set_mode(input.mode))
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum ClientEvent {
    Confirm {
        confirmation_id: String,
        allow: bool,
    },
    ResumeHumanInput {
        request_id: String,
        completed: bool,
    },
}

#[derive(Clone)]
struct Credentials {
    authorizer: Arc<dyn HostAuthorizer>,
    headers: HeaderMap,
    host: Option<String>,
}

impl Credentials {
    fn can_approve(&self, caller: &Principal) -> bool {
        self.authorizer
            .authorize(&self.headers, self.host.as_deref(), "decisions.write")
            .is_ok_and(|p| p.can_approve && p.same_owner(caller))
    }
}

async fn ws(
    State(state): State<Arc<RuntimeState>>,
    Extension(caller): Extension<Principal>,
    Extension(credentials): Extension<Credentials>,
    upgrade: WebSocketUpgrade,
) -> Response {
    state.upgrade_ws_with(caller, move |c| credentials.can_approve(c), upgrade)
}

fn event_visible(
    caller: &Principal,
    allow_supervisor: bool,
    owner: Option<&Principal>,
    event: &SessionEvent,
) -> bool {
    let same_workspace = owner.is_some_and(|o| o.workspace_id == caller.workspace_id);
    let controls = owner.is_some_and(|o| o.same_owner(caller))
        || (allow_supervisor && caller.can_approve && same_workspace);
    (caller.can_write && controls)
        || match event {
            SessionEvent::Killed { .. } => true,
            SessionEvent::ConfirmationRequired { .. } | SessionEvent::HumanInputRequired { .. } => {
                same_workspace
            }
            _ => false,
        }
}

async fn send_event(socket: &mut WebSocket, event: &SessionEvent) -> bool {
    match serde_json::to_string(event) {
        Ok(text) => socket.send(Message::text(text)).await.is_ok(),
        Err(_) => false,
    }
}

async fn send_snapshot(
    socket: &mut WebSocket,
    state: &RuntimeState,
    caller: &Principal,
    allow_supervisor: bool,
) -> bool {
    for event in state.snapshot_events(caller, allow_supervisor) {
        if !send_event(socket, &event).await {
            return false;
        }
    }
    true
}

async fn stream<F>(
    mut socket: WebSocket,
    mut events: broadcast::Receiver<(Option<Principal>, SessionEvent)>,
    state: Arc<RuntimeState>,
    caller: Principal,
    allow_supervisor: bool,
    can_approve: F,
) where
    F: Fn(&Principal) -> bool + Send + Sync,
{
    if !send_snapshot(&mut socket, &state, &caller, allow_supervisor).await {
        return;
    }
    loop {
        tokio::select! {
            event = events.recv() => {
                let (event_owner, event) = match event {
                    Ok(item) => item,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if !send_snapshot(&mut socket, &state, &caller, allow_supervisor).await {
                            break;
                        }
                        continue;
                    }
                    Err(_) => break,
                };
                if event_visible(&caller, allow_supervisor, event_owner.as_ref(), &event)
                    && !send_event(&mut socket, &event).await
                {
                    break;
                }
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    let accepted = match serde_json::from_str(&text) {
                        Ok(ClientEvent::Confirm { confirmation_id, allow }) => {
                            can_approve(&caller)
                                && state.confirm_controlled(&caller, allow_supervisor, &confirmation_id, allow)
                        }
                        Ok(ClientEvent::ResumeHumanInput { request_id, completed }) => {
                            can_approve(&caller)
                                && state.resume_human_input_controlled(
                                    &caller,
                                    allow_supervisor,
                                    &request_id,
                                    completed,
                                )
                        }
                        Err(_) => true,
                    };
                    if !accepted {
                        let rejected = json!({"event":"rejected","reason":"Permission denied"});
                        if socket.send(Message::text(rejected.to_string())).await.is_err() { break; }
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                _ => {}
            }
        }
    }
}

fn authorize(request: &mut Request, authorizer: Arc<dyn HostAuthorizer>) -> Result<(), AuthError> {
    let headers = request.headers();
    let host = match headers.get(header::HOST) {
        Some(value) => Some(value.to_str().map_err(|_| AuthError::Forbidden)?),
        None => request.uri().authority().map(|a| a.as_str()),
    };
    for origin in headers.get_all(header::ORIGIN) {
        let authority = origin.to_str().ok().and_then(|s| {
            s.strip_prefix("https://")
                .or_else(|| s.strip_prefix("http://"))
        });
        if authority.is_none() || authority != host {
            return Err(AuthError::Forbidden);
        }
    }
    let operation = match request.uri().path() {
        "/doctor" | "/observe" | "/ws" => "starfall.read",
        "/run" | "/stop" | "/pause" | "/resume" | "/mode" => "starfall.write",
        _ => return Ok(()),
    };
    let principal = authorizer.authorize(headers, host, operation)?;
    if request.uri().path() == "/ws" {
        let credentials = Credentials {
            authorizer,
            headers: headers.clone(),
            host: host.map(str::to_owned),
        };
        request.extensions_mut().insert(credentials);
    }
    request.extensions_mut().insert(principal);
    Ok(())
}

async fn access(
    State(authorizer): State<Arc<dyn HostAuthorizer>>,
    mut request: Request,
    next: Next,
) -> Response {
    let mut response = match authorize(&mut request, authorizer) {
        Ok(()) => next.run(request).await,
        Err(AuthError::Unauthorized) => (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({"error":"Authentication required"})),
        )
            .into_response(),
        Err(AuthError::Forbidden) => denied().into_response(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-cache".parse().unwrap());
    response
}

pub fn mounted_routes(state: Arc<RuntimeState>, authorizer: Arc<dyn HostAuthorizer>) -> Router {
    Router::new()
        .route("/health", get(|| async { Json(json!({"ok": true})) }))
        .route("/doctor", get(doctor))
        .route("/observe", get(observe))
        .route("/run", post(run))
        .route("/stop", post(stop))
        .route("/pause", post(pause))
        .route("/resume", post(resume))
        .route("/mode", post(mode))
        .route("/ws", get(ws))
        .fallback(|| async { (StatusCode::NOT_FOUND, Json(json!({"error":"Not found"}))) })
        .layer(middleware::from_fn_with_state(authorizer, access))
        .with_state(state)
}

pub fn starfall_routes(state: Arc<RuntimeState>) -> Router {
    mounted_routes(
        state,
        Arc::new(HostAuthPolicy::local_only("local")),
    )
}

pub fn starfall_router(state: Arc<RuntimeState>) -> Router {
    Router::new().nest("/v2/starfall", starfall_routes(state))
}

pub fn mounted_router(state: Arc<RuntimeState>, authorizer: Arc<dyn HostAuthorizer>) -> Router {
    Router::new().nest("/v2/starfall", mounted_routes(state, authorizer))
}

pub fn build_app_router(state: Arc<RuntimeState>, ui_dist_dir: Option<&Path>) -> Router {
    let router = starfall_router(state);
    if let Some(dir) = ui_dist_dir.filter(|d| d.is_dir()) {
        router.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(dir.join("index.html"))))
    } else {
        router
    }
}

pub async fn serve(
    state: Arc<RuntimeState>,
    bind: std::net::SocketAddr,
    ui_dir: Option<&Path>,
) -> Result<()> {
    let server = async {
        let listener = tokio::net::TcpListener::bind(bind).await?;
        eprintln!("Starfall listening on http://{}", listener.local_addr()?);
        axum::serve(listener, build_app_router(state.clone(), ui_dir)).await
    };
    let result = tokio::select! {
        result = server => result,
        signal = tokio::signal::ctrl_c() => signal,
    };
    let shutdown = state.shutdown().await;
    result?;
    shutdown
}
