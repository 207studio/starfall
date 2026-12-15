use crate::{
    AuthError, ConfirmBroker, ConstellationAuthPolicy, HostAuthorizer, Principal, StarfallBrain,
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
use sf_protocol::{DoctorReport, InputMode, TaskRunRequest, TaskRunStatus};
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
    mode: StdMutex<InputMode>,
}

impl RuntimeState {
    pub fn new(brain: impl Into<Arc<StarfallBrain>>) -> Self {
        let brain = brain.into();
        Self {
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

    pub async fn shutdown(&self) -> Result<()> {
        let mut active = self.active_task.lock().await;
        self.runs.lock().unwrap().closed = true;
        let stopped = self.brain.stop();
        let joined = if let Some(task) = active.as_mut() {
            match tokio::time::timeout(Duration::from_secs(2), &mut *task).await {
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

    pub async fn start_run(
        &self,
        owner: Principal,
        key: Option<&str>,
        input: RunInput,
    ) -> Result<TaskRunStatus, (StatusCode, Json<Value>)> {
        let mut active_task = self.active_task.lock().await;
        let mut history = self.runs.lock().unwrap();
        if history.closed {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error":"Runtime is shutting down"})),
            ));
        }
        let runs = &mut history.entries;
        let matches_key = |entry: &RunEntry| {
            key.is_some() && entry.key.as_deref() == key && entry.owner.same_owner(&owner)
        };
        if let Some(active) = runs.front().filter(|entry| entry.active()) {
            if !matches_key(active) {
                return Err((
                    StatusCode::CONFLICT,
                    Json(json!({"error":"Another task is already running"})),
                ));
            }
            return Ok(active.status.borrow().clone());
        }
        if let Some(entry) = runs.iter().find(|entry| matches_key(entry)) {
            return Ok(entry.status.borrow().clone());
        }
        let run = self
            .brain
            .prepare(input.resolve(self), None, owner.clone())
            .map_err(|e| {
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
        let pending = {
            let runs = self.runs.lock().unwrap();
            let active = runs.entries.front().filter(|entry| entry.active());
            if active.is_some_and(|entry| !entry.owner.same_owner(caller)) {
                return Err(denied());
            }
            self.brain.stop().map_err(error)?;
            active.map(|entry| entry.status.clone())
        };
        if let Some(mut progress) = pending {
            while progress.changed().await.is_ok() {}
        }
        Ok(json!({"ok": true}))
    }

    pub fn confirm_for(&self, caller: &Principal, id: &str, allow: bool) -> bool {
        let runs = self.runs.lock().unwrap();
        if !runs
            .entries
            .front()
            .is_some_and(|entry| entry.active() && entry.owner.same_owner(caller))
        {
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
        let events = self.brain.subscribe();
        upgrade
            .max_message_size(4096)
            .on_upgrade(move |socket| stream(socket, events, self, caller, can_approve))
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

#[derive(Deserialize)]
pub struct RunInput {
    pub task: String,
    pub mode: Option<InputMode>,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub target_app: Option<String>,
    pub max_turns: Option<u32>,
}

impl RunInput {
    pub fn resolve(self, state: &RuntimeState) -> TaskRunRequest {
        TaskRunRequest {
            task: self.task,
            mode: self.mode.unwrap_or_else(|| state.mode()),
            engine: self.engine,
            model: self.model,
            target_app: self.target_app,
            max_turns: self.max_turns.unwrap_or(state.brain.config.max_turns),
        }
    }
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

async fn stream<F>(
    mut socket: WebSocket,
    mut events: broadcast::Receiver<sf_protocol::SessionEvent>,
    state: Arc<RuntimeState>,
    caller: Principal,
    can_approve: F,
) where
    F: Fn(&Principal) -> bool + Send + Sync,
{
    loop {
        tokio::select! {
            event = events.recv() => {
                let event = match event {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                let Ok(text) = serde_json::to_string(&event) else { break };
                if socket.send(Message::text(text)).await.is_err() { break; }
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(ClientEvent::Confirm { confirmation_id, allow }) = serde_json::from_str(&text)
                        && (!can_approve(&caller) || !state.confirm_for(&caller, &confirmation_id, allow))
                    {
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
        "/run" | "/stop" | "/mode" => "starfall.write",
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
        .route("/mode", post(mode))
        .route("/ws", get(ws))
        .fallback(|| async { (StatusCode::NOT_FOUND, Json(json!({"error":"Not found"}))) })
        .layer(middleware::from_fn_with_state(authorizer, access))
        .with_state(state)
}

pub fn starfall_routes(state: Arc<RuntimeState>) -> Router {
    mounted_routes(
        state,
        Arc::new(ConstellationAuthPolicy::local_only("local")),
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
