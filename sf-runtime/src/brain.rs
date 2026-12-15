use crate::{AuditPhase, AuditReceipt, Principal, ReceiptSink};
use anyhow::{Context, Result, bail, ensure};
use sf_engine::{
    EngineError, EngineErrorKind, EngineImage, EngineManifest, EngineProbe, EngineRegistry,
    EngineSession, TokenLedger,
};
use sf_os::{ExecOutcome, OsBackend, RawFrame};
use sf_perception::{
    PerceptionEngine, PixelFormat, RawFrameInput, ax_coverage, normalize_and_hash,
};
use sf_protocol::{
    ActionCommand, ActionTelemetry, DoctorReport, EngineTransport, InputMode, PerceptionPacket,
    RunState, SafetyAction, SafetyVerdict, SessionEvent, TaskRunRequest, TaskRunStatus,
    UiTreeSnapshot, new_id,
};
use sf_safety::{HeldGuard, HeldState, KillReason, KillSwitch, SafetyGate};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Notify, OwnedMutexGuard, broadcast, oneshot, watch};

#[derive(Clone, Debug)]
pub struct BrainConfig {
    pub mode: InputMode,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub target_app: Option<String>,
    pub max_turns: u32,
    pub exclude_bundle_ids: Vec<String>,
    pub confirm_timeout_ms: u64,
}

impl Default for BrainConfig {
    fn default() -> Self {
        Self {
            mode: InputMode::DryRun,
            engine: None,
            model: None,
            target_app: None,
            max_turns: 8,
            exclude_bundle_ids: Vec::new(),
            confirm_timeout_ms: 15_000,
        }
    }
}

struct Pending {
    id: String,
    reply: oneshot::Sender<bool>,
}

#[derive(Clone, Default)]
pub struct ConfirmBroker(Arc<Mutex<Option<Pending>>>);

impl ConfirmBroker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, id: impl Into<String>) -> oneshot::Receiver<bool> {
        let (reply, receiver) = oneshot::channel();
        *self.0.lock().unwrap() = Some(Pending {
            id: id.into(),
            reply,
        });
        receiver
    }

    fn consume(&self, id: &str) -> Option<oneshot::Sender<bool>> {
        self.0
            .lock()
            .unwrap()
            .take_if(|pending| pending.id == id)
            .map(|pending| pending.reply)
    }

    pub fn confirm(&self, id: &str, allow: bool) {
        let _ = self.confirm_checked(id, allow);
    }

    pub fn confirm_checked(&self, id: &str, allow: bool) -> bool {
        if let Some(reply) = self.consume(id) {
            let _ = reply.send(allow);
            true
        } else {
            false
        }
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().take();
    }

    pub fn cancel_all(&self) {
        self.clear();
    }
}

pub struct StarfallBrain {
    pub config: BrainConfig,
    backend: Arc<dyn OsBackend>,
    perception: Mutex<PerceptionEngine>,
    gate: SafetyGate,
    pub killswitch: KillSwitch,
    wake: Notify,
    registry: EngineRegistry,
    sink: Option<Arc<dyn ReceiptSink>>,
    confirmations: Arc<Mutex<Option<ConfirmBroker>>>,
    events: broadcast::Sender<SessionEvent>,
    active: Arc<tokio::sync::Mutex<()>>,
    active_cli: Arc<AtomicUsize>,
    dispatch: Mutex<()>,
}

struct TrackedSession {
    engine: EngineSession,
    _cli: Option<ActiveCli>,
}

struct ActiveCli(Arc<AtomicUsize>);

impl Drop for ActiveCli {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct Run {
    pub status: TaskRunStatus,
    request: TaskRunRequest,
    action: Option<ActionCommand>,
    cleanup: Option<Arc<dyn OsBackend>>,
    owner: Principal,
    confirmations: Arc<Mutex<Option<ConfirmBroker>>>,
    _permit: OwnedMutexGuard<()>,
    pub progress: watch::Sender<TaskRunStatus>,
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(broker) = self.confirmations.lock().unwrap().take() {
            broker.cancel_all();
        }
        if let Some(backend) = self.cleanup.take() {
            let _ = backend.release_all();
        }
    }
}

struct Observation {
    tree: UiTreeSnapshot,
    packet: PerceptionPacket,
    text: String,
    observe_us: u64,
    diff_us: u64,
}

#[derive(Default)]
struct TurnCost {
    observe_us: u64,
    diff_us: u64,
    infer_us: u64,
    tokens_used: usize,
    tokens_saved: usize,
}

#[derive(Default)]
struct Recovery {
    repaired: bool,
    respawned: bool,
    confirmed: Vec<String>,
    mutations: Vec<ActionCommand>,
}

impl Recovery {
    fn record(&mut self, cmd: &ActionCommand) {
        self.confirmed.push(match cmd.target_ref() {
            Some(target) => format!("{} {target}", cmd.verb()),
            None => cmd.verb().into(),
        });
        if cmd.is_mutating() {
            self.mutations.push(cmd.clone());
        }
    }

    async fn plan(
        &mut self,
        brain: &StarfallBrain,
        session: &mut EngineSession,
        manifest: &EngineManifest,
        req: &TaskRunRequest,
        tree: &mut UiTreeSnapshot,
        jpeg: Option<&str>,
    ) -> Result<(Vec<ActionCommand>, u32)> {
        let dry_run = req.mode == InputMode::DryRun;
        let mut image = jpeg
            .filter(|_| manifest.supports_image)
            .map(|data| EngineImage::Base64 {
                mime_type: "image/jpeg",
                data,
            });
        let mut attempt = 1;
        let mut prompt = req.task.clone();
        loop {
            let error = match session
                .plan_with_context(&prompt, tree, image, dry_run, &self.confirmed)
                .await
            {
                Ok(commands) => return Ok((commands, attempt)),
                Err(error) => error,
            };
            if brain.killswitch.is_tripped() {
                return Err(error);
            }
            match error.downcast_ref::<EngineError>().map(|e| e.kind) {
                Some(EngineErrorKind::MalformedOutput) if !self.repaired => {
                    self.repaired = true;
                    prompt.push_str("\nPrevious response had no valid action lines. Reply with action lines only.");
                }
                Some(EngineErrorKind::TransportClosed | EngineErrorKind::ProcessExited)
                    if !self.respawned =>
                {
                    self.respawned = true;
                    let fresh = normalize_and_hash(
                        brain
                            .backend
                            .capture_tree(req.target_app.as_deref(), 1500)?,
                    );
                    ensure!(
                        fresh.app_pid == tree.app_pid,
                        "Target changed during recovery"
                    );
                    *tree = fresh;
                    image = None;
                    if !dry_run && !self.confirmed.is_empty() {
                        prompt.push_str("\nDo not repeat already executed actions. Confirmed: ");
                        prompt.push_str(&self.confirmed.join("; "));
                    }
                    *session = EngineSession::new(manifest, req.model.as_deref())?;
                }
                _ => return Err(error),
            }
            attempt += 1;
        }
    }
}

fn timestamp_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

struct AuditLog<'a> {
    sink: &'a dyn ReceiptSink,
    receipt: Mutex<AuditReceipt>,
}

impl<'a> AuditLog<'a> {
    fn new(sink: &'a dyn ReceiptSink, owner: &Principal, run_id: &str) -> Self {
        Self {
            sink,
            receipt: Mutex::new(AuditReceipt {
                run_id: run_id.into(),
                workspace_id: owner.workspace_id.clone(),
                subject: owner.subject.clone(),
                seq: 0,
                turn_id: String::new(),
                attempt_id: String::new(),
                command_verb: String::new(),
                target_hash: String::new(),
                phase: AuditPhase::Intent,
                ok: false,
                via: String::new(),
                timestamp_ms: 0,
            }),
        }
    }

    fn intent(&self, cmd: &ActionCommand, context: Option<(u32, u32, &str)>) {
        let mut receipt = self.receipt.lock().unwrap();
        if let Some((turn, attempt, hash)) = context {
            receipt.turn_id = format!("turn-{turn}");
            receipt.attempt_id = format!("attempt-{attempt}");
            receipt.target_hash = hash.to_owned();
        }
        receipt.seq += 1;
        receipt.phase = AuditPhase::Intent;
        receipt.command_verb = cmd.verb().into();
        receipt.timestamp_ms = timestamp_ms();
        receipt.ok = false;
        receipt.via.clear();
        self.sink.record(receipt.clone());
    }

    fn result(&self, outcome: &ExecOutcome) {
        let mut receipt = self.receipt.lock().unwrap();
        receipt.phase = AuditPhase::Result;
        receipt.ok = outcome.ok;
        receipt.timestamp_ms = timestamp_ms();
        receipt.via = match outcome.via.as_str() {
            via @ ("dry_run" | "local" | "blocked" | "release" | "hid" | "post_to_pid"
            | "AXFocus" | "AXValue" | "AXPress" | "CGEventPostToPid" | "CGEventPost"
            | "SendInput" | "PostMessage" | "UIA") => via,
            _ => "backend",
        }
        .into();
        self.sink.record(receipt.clone());
    }
}

fn micros(start: Instant) -> u64 {
    start.elapsed().as_micros() as u64
}

fn mask_secure_fields(frame: &mut RawFrame, tree: &UiTreeSnapshot) -> Result<()> {
    let d = &frame.display;
    ensure!(
        d.width_pt > 0.0 && d.height_pt > 0.0,
        "Invalid display dimensions"
    );
    let range = |start: i32, length: u32, origin: i32, pts: f32, px: u32| {
        let scale = f64::from(px) / f64::from(pts);
        let offset = f64::from(start) - f64::from(origin);
        let lo = (offset * scale).floor() as usize;
        let hi = ((offset + f64::from(length)) * scale).ceil() as usize;
        lo.min(px as usize)..hi.min(px as usize)
    };
    for node in tree.nodes.iter().filter(|node| node.secure) {
        let r = node.bounds;
        let x = range(r.x, r.w, d.origin_x, d.width_pt, frame.width);
        let y = range(r.y, r.h, d.origin_y, d.height_pt, frame.height);
        for row in y {
            let offset = row
                .checked_mul(frame.bytes_per_row)
                .context("Invalid stride")?;
            let pixels = frame
                .bgra
                .get_mut(offset..)
                .and_then(|line| line.get_mut(x.start * 4..x.end * 4))
                .context("Invalid frame")?;
            pixels.fill(0);
        }
    }
    Ok(())
}

impl StarfallBrain {
    pub fn new(backend: Arc<dyn OsBackend>, config: BrainConfig) -> Self {
        Self::with_registry(backend, config, EngineRegistry::builtin())
    }

    pub fn with_registry(
        backend: Arc<dyn OsBackend>,
        config: BrainConfig,
        registry: EngineRegistry,
    ) -> Self {
        Self {
            config,
            backend,
            perception: Mutex::default(),
            gate: SafetyGate::new(),
            killswitch: KillSwitch::new(),
            wake: Notify::new(),
            registry,
            sink: None,
            confirmations: Arc::default(),
            events: broadcast::channel(256).0,
            active: Arc::default(),
            active_cli: Arc::default(),
            dispatch: Mutex::default(),
        }
    }

    pub fn with_receipt_sink(mut self, sink: Arc<dyn ReceiptSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.events.subscribe()
    }

    pub fn active_cli_processes(&self) -> usize {
        self.active_cli.load(Ordering::Relaxed)
    }

    fn emit(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }

    fn status(&self, status: &TaskRunStatus) {
        self.emit(SessionEvent::StatusChanged {
            status: status.clone(),
        });
    }

    pub fn doctor_report(&self) -> DoctorReport {
        let permissions = self.backend.check_permissions(false);
        let engines = self.registry.discover_all();
        let recommended_engine = EngineProbe::auto_select(&engines).map(|e| e.id.clone());
        let ready = permissions.tier0_ax_ready
            && recommended_engine.as_deref().is_some_and(|id| id != "demo");
        DoctorReport {
            os: self.backend.os_name().into(),
            arch: std::env::consts::ARCH.into(),
            permissions,
            engines,
            recommended_engine,
            first_run_clicks_required: if ready { 1 } else { 2 },
        }
    }

    pub fn observe(
        &self,
        target_app: Option<&str>,
        force_vision: bool,
    ) -> Result<(UiTreeSnapshot, PerceptionPacket, String)> {
        let mut engine = self.perception.lock().unwrap();
        let obs = self.capture(
            &mut engine,
            target_app.or(self.config.target_app.as_deref()),
            force_vision,
        )?;
        Ok((obs.tree, obs.packet, obs.text))
    }

    fn capture(
        &self,
        engine: &mut PerceptionEngine,
        target: Option<&str>,
        force: bool,
    ) -> Result<Observation> {
        let start = Instant::now();
        let tree = self.backend.capture_tree(target, 1500)?;
        let frame = if force || ax_coverage(&tree) < 0.35 {
            let mut frame = self
                .backend
                .capture_screen(Some(tree.display.id), &self.config.exclude_bundle_ids)?;
            mask_secure_fields(&mut frame, &tree)?;
            Some(frame)
        } else {
            None
        };
        let observe_us = micros(start);
        let diff = Instant::now();
        let input = frame.as_ref().map(|f| RawFrameInput {
            bytes: &f.bgra,
            width: f.width,
            height: f.height,
            bytes_per_row: f.bytes_per_row,
            format: PixelFormat::Bgra,
            timestamp_ms: f.timestamp_ms,
        });
        let (packet, text) = engine.process(tree.clone(), input, force)?;
        let tree = match &packet.delta {
            sf_protocol::UiDelta::Full(normalized) => normalized.clone(),
            _ => normalize_and_hash(tree),
        };
        Ok(Observation {
            tree,
            packet,
            text,
            observe_us,
            diff_us: micros(diff),
        })
    }

    pub fn stop(&self) -> Result<()> {
        self.killswitch.trip(KillReason::Manual);
        if let Some(broker) = self.confirmations.lock().unwrap().as_ref() {
            broker.cancel_all();
        }
        self.wake.notify_one();
        let _lock = self.dispatch.lock().unwrap();
        let released = self.backend.release_all();
        self.emit(SessionEvent::Killed {
            reason: "Manual stop".into(),
        });
        released
    }

    async fn cancelled(&self) {
        while !self.killswitch.is_tripped() {
            tokio::select! {
                _ = self.wake.notified() => {},
                _ = tokio::time::sleep(Duration::from_millis(25)) => {},
            }
        }
    }

    pub(crate) fn prepare(
        &self,
        mut request: TaskRunRequest,
        action: Option<ActionCommand>,
        owner: Principal,
    ) -> Result<Run> {
        let permit = self
            .active
            .clone()
            .try_lock_owned()
            .context("A task is already running")?;
        self.killswitch.reset();
        if request.target_app.is_none() {
            request.target_app.clone_from(&self.config.target_app);
        }
        if request.model.is_none() {
            request.model.clone_from(&self.config.model);
        }
        let status = TaskRunStatus {
            run_id: new_id(),
            state: RunState::Running,
            mode: request.mode,
            engine: String::new(),
            turn: 0,
            commands_executed: 0,
            tokens_used: 0,
            tokens_saved: 0,
            summary: String::new(),
            error: None,
        };
        let mut run = Run {
            owner,
            confirmations: self.confirmations.clone(),
            progress: watch::channel(status.clone()).0,
            status,
            action,
            cleanup: Some(self.backend.clone()),
            _permit: permit,
            request,
        };
        ensure!(
            !run.request.task.trim().is_empty() && run.request.max_turns > 0,
            "Task and positive max_turns required"
        );
        run.status.engine = match run
            .request
            .engine
            .as_deref()
            .or(self.config.engine.as_deref())
        {
            _ if run.action.is_some() => "local".into(),
            None | Some("auto") => self
                .registry
                .auto_select()
                .or_else(|| self.registry.get("demo"))
                .context("No eligible engine")?
                .id
                .clone(),
            Some(id) => self.registry.get(id).context("Unknown engine")?.id.clone(),
        };
        run.progress.send_replace(run.status.clone());
        self.status(&run.status);
        Ok(run)
    }

    pub async fn run_task(
        &self,
        req: TaskRunRequest,
        confirm_rx: Option<ConfirmBroker>,
    ) -> Result<TaskRunStatus> {
        let run = self.prepare(req, None, Principal::local("local"))?;
        Ok(self.run(run, confirm_rx).await)
    }

    pub async fn act(
        &self,
        command: ActionCommand,
        mode: InputMode,
        target_app: Option<String>,
        broker: Option<ConfirmBroker>,
    ) -> Result<TaskRunStatus> {
        let request = TaskRunRequest {
            task: "Local action".into(),
            mode,
            target_app,
            engine: None,
            model: None,
            max_turns: 1,
        };
        let run = self.prepare(request, Some(command), Principal::local("local"))?;
        Ok(self.run(run, broker).await)
    }

    pub(crate) async fn run(&self, mut run: Run, broker: Option<ConfirmBroker>) -> TaskRunStatus {
        *self.confirmations.lock().unwrap() = broker.clone();
        let mut session = None;
        let result = tokio::select! {
            biased;
            _ = self.cancelled() => Ok(()),
            result = self.execute(&mut run, broker.as_ref(), &mut session) => result,
        };
        if self.killswitch.is_tripped()
            && let Some(session) = session.as_mut()
        {
            let _ = session.engine.interrupt().await;
        }
        drop(session);
        let cleanup = self.backend.release_all();
        if cleanup.is_ok() {
            run.cleanup = None;
        }
        let status = &mut run.status;
        if let Err(e) = cleanup {
            status.state = RunState::Failed;
            status.error = Some(format!("Input release failed: {e}"));
        } else if let Some(reason) = self.killswitch.reason() {
            status.state = RunState::Stopped;
            status.summary = format!("Stopped ({reason:?})");
        } else if let Err(e) = result {
            status.state = RunState::Failed;
            status.error = Some(match e.downcast_ref::<EngineError>() {
                Some(engine) if let Some(tail) = &engine.stderr_tail => {
                    format!("{}: {}", engine.message, tail.trim())
                }
                _ => e.to_string(),
            });
        }
        let status = status.clone();
        run.progress.send_replace(status.clone());
        drop(run);
        self.status(&status);
        status
    }

    async fn execute(
        &self,
        run: &mut Run,
        broker: Option<&ConfirmBroker>,
        session: &mut Option<TrackedSession>,
    ) -> Result<()> {
        let req = &run.request;
        let status = &mut run.status;
        let target = req.target_app.as_deref();
        let manifest = if run.action.is_none() {
            let manifest = self
                .registry
                .get(&status.engine)
                .context("Unknown engine")?;
            let engine = EngineSession::new(manifest, req.model.as_deref())?;
            let cli = match manifest.transport {
                EngineTransport::BuiltinDemo | EngineTransport::DirectHttp => None,
                _ => {
                    self.active_cli.fetch_add(1, Ordering::Relaxed);
                    Some(ActiveCli(self.active_cli.clone()))
                }
            };
            *session = Some(TrackedSession { engine, _cli: cli });
            Some(manifest)
        } else {
            None
        };
        let mut perception = Box::<PerceptionEngine>::default();
        let mut ledger = TokenLedger::default();
        let audit = self
            .sink
            .as_deref()
            .map(|sink| AuditLog::new(sink, &run.owner, &status.run_id));
        let dispatch_action =
            |cmd: &ActionCommand, context: Option<(u32, u32, &UiTreeSnapshot)>| {
                if let Some(log) = &audit {
                    log.intent(
                        cmd,
                        context.map(|(turn, attempt, tree)| (turn, attempt, tree.hash.as_str())),
                    );
                }
                let outcome = self
                    .backend
                    .execute(cmd, req.mode, context.map(|(_, _, tree)| tree), target)
                    .unwrap_or_else(|e| ExecOutcome {
                        via: "backend".into(),
                        error: Some(e.to_string()),
                        ..Default::default()
                    });
                if let Some(log) = &audit {
                    log.result(&outcome);
                }
                outcome
            };
        let mut held = HeldState::default();
        let mut guard = HeldGuard::new(&mut held, |cmd| {
            dispatch_action(&cmd, None);
        });
        let mut last = Instant::now();
        let mut force_vision = false;
        let mut recovery = Recovery::default();
        for turn in 1..=req.max_turns {
            if self.killswitch.is_tripped() {
                return Ok(());
            }
            status.turn = turn;
            let obs = self.capture(&mut perception, target, force_vision)?;
            force_vision = false;
            let packet = obs.packet;
            let used = packet.estimated_tokens;
            let saved = sf_perception::FREEFALL_TOKENS_PER_TURN.saturating_sub(used);
            ledger.record_turn(used, last.elapsed().as_millis() as u64);
            last = Instant::now();
            status.tokens_used = ledger.starfall_tokens;
            status.tokens_saved = ledger.tokens_saved();
            self.emit(SessionEvent::Perception {
                tier: packet.tier,
                ax_coverage: packet.ax_coverage,
                tokens_used: used,
                tokens_saved: saved,
                dirty_rects: packet.dirty_rects,
            });
            if self.killswitch.is_tripped() {
                return Ok(());
            }
            let mut tree = obs.tree;
            let infer = Instant::now();
            let (commands, attempt) =
                if let (Some(session), Some(manifest)) = (session.as_mut(), manifest) {
                    recovery
                        .plan(
                            self,
                            &mut session.engine,
                            manifest,
                            req,
                            &mut tree,
                            packet.tile_jpeg_b64.as_deref(),
                        )
                        .await?
                } else {
                    (vec![run.action.take().context("Missing action")?], 1)
                };
            let mut cost = TurnCost {
                observe_us: obs.observe_us,
                diff_us: obs.diff_us,
                infer_us: micros(infer),
                tokens_used: used,
                tokens_saved: saved,
            };
            let mut commands = commands.into_iter();
            while let Some(cmd) = commands.next() {
                tokio::task::yield_now().await;
                if self.killswitch.is_tripped() {
                    return Ok(());
                }
                if (recovery.respawned || recovery.repaired) && recovery.mutations.contains(&cmd) {
                    continue;
                }
                let seq = u64::from(status.commands_executed) + 1;
                let verdict = self.gate.assess(&cmd, Some(&tree));
                if verdict.action != SafetyAction::Deny {
                    self.emit(SessionEvent::CommandPlanned {
                        seq,
                        command: cmd.clone(),
                    });
                }
                self.emit(SessionEvent::SafetyChecked {
                    seq,
                    verdict: verdict.clone(),
                });
                if verdict.action == SafetyAction::Deny {
                    bail!("{}", verdict.reason);
                }
                if verdict.action == SafetyAction::Confirm && req.mode != InputMode::DryRun {
                    let Some(broker) = broker else {
                        status.state = RunState::Stopped;
                        status.error = Some(
                            "Approval required but no confirmation channel is available".into(),
                        );
                        return Ok(());
                    };
                    if !self
                        .approve(status, &run.progress, broker, &cmd, &verdict)
                        .await
                    {
                        status.state = RunState::Stopped;
                        status.summary = "Confirmation declined or expired".into();
                        return Ok(());
                    }
                    let current = normalize_and_hash(self.backend.capture_tree(target, 1500)?);
                    ensure!(
                        current.hash == tree.hash,
                        "Target changed during confirmation"
                    );
                }
                let dispatch = Instant::now();
                let outcome = {
                    let _lock = self.dispatch.lock().unwrap();
                    if self.killswitch.is_tripped() {
                        return Ok(());
                    }
                    let send = match cmd {
                        ActionCommand::Wait { .. } => &ActionCommand::Wait { ms: 0 },
                        _ => &cmd,
                    };
                    dispatch_action(send, Some((turn, attempt, &tree)))
                };
                let dispatch_us = micros(dispatch);
                let settle = Instant::now();
                let mut refresh = None;
                if outcome.ok {
                    guard.track(&cmd);
                    recovery.record(&cmd);
                    if let ActionCommand::Wait { ms } = cmd
                        && req.mode != InputMode::DryRun
                    {
                        tokio::time::sleep(Duration::from_millis(ms.into())).await;
                    }
                    if let ActionCommand::Say { text } = &cmd {
                        self.emit(SessionEvent::Say { text: text.clone() });
                    }
                    force_vision |= matches!(cmd, ActionCommand::Inspect { .. });
                    status.commands_executed += 1;
                    run.progress.send_replace(status.clone());
                    if commands.len() > 0
                        && req.mode != InputMode::DryRun
                        && (cmd.is_mutating() || matches!(cmd, ActionCommand::Wait { .. }))
                    {
                        refresh = Some(
                            self.backend
                                .capture_tree(target, 1500)
                                .map(normalize_and_hash),
                        );
                    }
                }
                let turn = std::mem::take(&mut cost);
                let telemetry = ActionTelemetry {
                    seq,
                    command_verb: cmd.verb().into(),
                    via: outcome.via.clone(),
                    observe_us: turn.observe_us,
                    diff_us: turn.diff_us,
                    infer_us: turn.infer_us,
                    safety_us: verdict.elapsed_us,
                    dispatch_us,
                    settle_us: micros(settle),
                    tokens_used: turn.tokens_used,
                    tokens_saved: turn.tokens_saved,
                };
                self.emit(SessionEvent::CommandExecuted {
                    seq,
                    ok: outcome.ok,
                    via: outcome.via,
                    error: outcome.error.clone(),
                    observed: outcome.observed,
                    telemetry,
                });
                ensure!(
                    outcome.ok,
                    "{}",
                    outcome.error.as_deref().unwrap_or("Action failed")
                );
                if let ActionCommand::Done { summary } = cmd {
                    status.state = RunState::Done;
                    status.summary = summary;
                    return Ok(());
                }
                if session.is_none() {
                    status.state = RunState::Done;
                    status.summary = "Action complete".into();
                    return Ok(());
                }
                if let Some(live) = refresh {
                    let live = live?;
                    ensure!(live.app_pid == tree.app_pid, "Target changed");
                    tree = live;
                }
            }
        }
        status.state = RunState::Stopped;
        status.summary = "Turn limit reached".into();
        Ok(())
    }

    async fn approve(
        &self,
        status: &mut TaskRunStatus,
        progress: &watch::Sender<TaskRunStatus>,
        broker: &ConfirmBroker,
        cmd: &ActionCommand,
        verdict: &SafetyVerdict,
    ) -> bool {
        let id = new_id();
        let reply = broker.register(&id);
        if self.killswitch.is_tripped() {
            broker.clear();
            return false;
        }
        let timeout_ms = self.config.confirm_timeout_ms;
        let limit = Duration::from_millis(timeout_ms);
        let start = Instant::now();
        status.state = RunState::NeedsConfirmation;
        progress.send_replace(status.clone());
        self.status(status);
        self.emit(SessionEvent::ConfirmationRequired {
            confirmation_id: id.clone(),
            command: cmd.clone(),
            verdict: verdict.clone(),
            timeout_ms,
        });
        let allowed = matches!(tokio::time::timeout(limit, reply).await, Ok(Ok(true)))
            && start.elapsed() < limit;
        broker.consume(&id);
        if allowed {
            status.state = RunState::Running;
            progress.send_replace(status.clone());
            self.status(status);
        }
        allowed
    }
}
