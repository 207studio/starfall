use crate::{
    ABSOLUTE_MAX_TURNS, AdaptiveBudget, AuditPhase, AuditReceipt, BrowserAction, BrowserExecutor,
    BudgetDecision, CompletionGate, DEFAULT_EXTENSION_STEP, DEFAULT_HARD_MAX_TURNS,
    DEFAULT_MAX_CONTEXT_TOKENS, DEFAULT_STAGNATION_LIMIT, DEFAULT_TRANSIENT_RETRIES,
    DispatchShield, DisplayLockTable, EvidenceBundle, HumanInputBroker, MemoKind, MemoStore,
    PartialReplanTracker, PendingHumanInput, Principal, ProfileStep, RaisedShield, ReceiptSink,
    RunIntent, ShellExecutor, SkillCache, StepReceipt,
    adaptive::{
        COMPACT_KEEP_STEPS, command_signature, compact_steps, format_step, format_step_detail,
        push_bounded_note, push_bounded_step,
    },
    classify_step_profile,
    decider::{DoneCheck, LocalDecider},
    format_suffix_replan_prompt,
    intent::Steering,
    now_ms, parse_profile_steps, profile_tool_prompt, requires_display_lock,
};
use anyhow::{Context, Result, bail, ensure};
use sf_engine::{
    EngineError, EngineErrorKind, EngineImage, EngineManifest, EngineProbe, EngineRegistry,
    EngineSession, PlanContext, RoleResolver, TokenLedger, estimate_text_tokens,
};
use sf_execution::{
    AllowAllSurfacePolicy, DenyAllSecretFiller, LatchAdmit, LatchStore, PolicyBackend,
    SecretFiller, SurfacePolicy, SurfaceVerdict,
};
use sf_os::{ExecOutcome, OsBackend, RawFrame, WindowProbe};
use sf_overlay::{OverlayHandle, OverlayPhase};
use sf_perception::{
    DEFAULT_VISION_AX_THRESHOLD, PerceptionEngine, PixelFormat, RawFrameInput, SomMark,
    TargetResolution, active_window_crop, ax_coverage, build_grounding_request, diff_trees,
    encode_som_overlay, encode_zoomed_crop, needs_vision_grounding, normalize_and_hash,
    parse_grounded_targets_scaled, render_grounded_ir, render_som_legend, resolve_ax_target,
    summarize_delta,
};
use sf_protocol::{
    ActionCommand, ActionTelemetry, AssessmentTier, AssessmentVerdict, DoctorReport,
    EngineTransport, FillRequest, InputMode, MouseButton, PerceptionPacket, PerceptionTier, Point,
    Rect, RolePlan, RunCheckpoint, RunState, SafetyAction, SafetyVerdict, SessionEvent,
    StepProfile, StopReason, TaskRunRequest, TaskRunStatus, UiDelta, UiNode, UiTreeSnapshot,
    WindowSummary, new_id,
};
use sf_safety::{HeldGuard, HeldState, KillReason, KillSwitch, SafetyGate};
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, OwnedMutexGuard, broadcast, mpsc, oneshot, watch};

const CHECKPOINT_HISTORY_PER_OWNER: usize = 64;
const COMPLETED_TOMBSTONE_LIMIT_PER_OWNER: usize = 64;
const MAX_CHECKPOINT_OWNERS_PER_WORKSPACE: usize = 64;
const MAX_CHECKPOINT_WORKSPACES: usize = 64;
const DEFAULT_COMPUTER_ID: &str = "local";
const PROFILE_OUTPUT_LIMIT: usize = 1200;
const MAX_CONSECUTIVE_ACTION_FAILURES: u32 = 6;
const MAX_FAKE_DONE_REJECTIONS: u32 = 2;
const MAX_STEP_LOG: usize = 16;
const MAX_MUTATION_SIGS: usize = 64;
const INLINE_SHELL_OUTPUT_LIMIT: usize = 500;
const INSPECT_ZOOM_MAX_EDGE: u32 = 640;
const INSPECT_ZOOM_QUALITY: u8 = 82;
const SOM_MAX_EDGE: u32 = 1280;
const SOM_QUALITY: u8 = 80;
const SOM_MAX_MARKS: usize = 36;
const BREAK_TURN_DRAIN_MS: u64 = 600;
const SKILL_APP_SETTLE_TRIES: usize = 16;
const SKILL_APP_SETTLE_STEP_MS: u64 = 50;
const INLINE_OPEN_SETTLE_TRIES: usize = 5;
const INLINE_OPEN_SETTLE_STEP_MS: u64 = 50;
const ADAPTIVE_WAIT_FLOOR_MS: u64 = 150;
const ADAPTIVE_WAIT_POLL_MS: u64 = 60;
const ADAPTIVE_WAIT_MAX_MS: u64 = 3_000;
const TOOLLESS_REMINDER: &str = "\nReminder: no tools are available to you here. Do not call any; only action lines count. Reply now with action lines only.";
const TURN_LIMIT_FAILURE: &str = "플래너가 도구만 쓰다가 턴 한도를 넘겨서 실행할 동작을 받지 못했어요. 다시 안내하고 새 세션으로도 시도했지만 같았어요. 잠시 뒤 다시 시도하거나 다른 모델을 골라 주세요.";

#[derive(Clone, Debug)]
pub struct BrainConfig {
    pub mode: InputMode,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub target_app: Option<String>,
    pub max_turns: u32,
    pub hard_max_turns: u32,
    pub max_context_tokens: usize,
    pub stagnation_limit: u32,
    pub extension_step: u32,
    pub max_transient_retries: u32,
    pub exclude_bundle_ids: Vec<String>,
    pub confirm_timeout_ms: u64,
    pub allow_demo_fallback: bool,
}

impl Default for BrainConfig {
    fn default() -> Self {
        Self {
            mode: InputMode::DryRun,
            engine: None,
            model: None,
            target_app: None,
            max_turns: 8,
            hard_max_turns: DEFAULT_HARD_MAX_TURNS,
            max_context_tokens: DEFAULT_MAX_CONTEXT_TOKENS,
            stagnation_limit: DEFAULT_STAGNATION_LIMIT,
            extension_step: DEFAULT_EXTENSION_STEP,
            max_transient_retries: DEFAULT_TRANSIENT_RETRIES,
            exclude_bundle_ids: Vec::new(),
            confirm_timeout_ms: 15_000,
            allow_demo_fallback: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointError {
    NotFound,
    Forbidden,
    AlreadyCompleted,
}

impl std::fmt::Display for CheckpointError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("Checkpoint not found"),
            Self::Forbidden => f.write_str("Permission denied for checkpoint"),
            Self::AlreadyCompleted => f.write_str("Completed run cannot be resumed"),
        }
    }
}

impl std::error::Error for CheckpointError {}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingConfirmation {
    pub confirmation_id: String,
    pub command: String,
    pub reason: String,
}

struct Pending {
    meta: PendingConfirmation,
    event: Option<(SessionEvent, Instant)>,
    reply: oneshot::Sender<bool>,
}

#[derive(Clone, Default)]
pub struct ConfirmBroker(Arc<Mutex<Option<Pending>>>);

impl ConfirmBroker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, id: impl Into<String>) -> oneshot::Receiver<bool> {
        self.register_with(id, String::new(), String::new())
    }

    pub fn register_with(
        &self,
        id: impl Into<String>,
        command: impl Into<String>,
        reason: impl Into<String>,
    ) -> oneshot::Receiver<bool> {
        self.register_pending(id, command, reason, None)
    }

    fn register_pending(
        &self,
        id: impl Into<String>,
        command: impl Into<String>,
        reason: impl Into<String>,
        event: Option<(SessionEvent, Instant)>,
    ) -> oneshot::Receiver<bool> {
        let (reply, receiver) = oneshot::channel();
        *self.0.lock().unwrap() = Some(Pending {
            meta: PendingConfirmation {
                confirmation_id: id.into(),
                command: command.into(),
                reason: reason.into(),
            },
            event,
            reply,
        });
        receiver
    }

    pub fn pending(&self) -> Option<PendingConfirmation> {
        self.0.lock().unwrap().as_ref().map(|p| p.meta.clone())
    }

    pub(crate) fn pending_event(&self) -> Option<SessionEvent> {
        let guard = self.0.lock().unwrap();
        let (event, deadline) = guard.as_ref()?.event.as_ref()?;
        let mut event = event.clone();
        if let SessionEvent::ConfirmationRequired { timeout_ms, .. } = &mut event {
            *timeout_ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u64;
        }
        Some(event)
    }

    fn consume(&self, id: &str) -> Option<oneshot::Sender<bool>> {
        self.0
            .lock()
            .unwrap()
            .take_if(|pending| pending.meta.confirmation_id == id)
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

#[derive(Clone)]
struct StoredCheckpoint {
    checkpoint: RunCheckpoint,
    intent: RunIntent,
    parent: Option<(Principal, String)>,
    seq: u64,
}

#[derive(Default)]
struct OwnerCheckpoints {
    resumable: VecDeque<StoredCheckpoint>,
    completed_ids: VecDeque<String>,
}

#[derive(Default)]
struct CheckpointStore {
    active_ids: HashSet<String>,
    next_seq: u64,
    by_workspace: VecDeque<(String, VecDeque<(Principal, OwnerCheckpoints)>)>,
}

impl CheckpointStore {
    fn next_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        seq
    }

    fn find_workspace(
        &self,
        workspace_id: &str,
    ) -> Option<&VecDeque<(Principal, OwnerCheckpoints)>> {
        self.by_workspace
            .iter()
            .find(|(ws, _)| ws == workspace_id)
            .map(|(_, owners)| owners)
    }

    fn find_owner(&self, owner: &Principal) -> Option<&OwnerCheckpoints> {
        self.find_workspace(&owner.workspace_id).and_then(|owners| {
            owners
                .iter()
                .find(|(existing_owner, _)| existing_owner.same_owner(owner))
                .map(|(_, bucket)| bucket)
        })
    }

    fn find_owner_mut(&mut self, owner: &Principal) -> Option<&mut OwnerCheckpoints> {
        self.by_workspace
            .iter_mut()
            .find(|(ws, _)| ws == &owner.workspace_id)
            .and_then(|(_, owners)| {
                owners
                    .iter_mut()
                    .find(|(existing_owner, _)| existing_owner.same_owner(owner))
                    .map(|(_, bucket)| bucket)
            })
    }

    fn any_checkpoint_id(&self, id: &str) -> bool {
        self.by_workspace.iter().any(|(_, owners)| {
            owners.iter().any(|(_, bucket)| {
                bucket.resumable.iter().any(|s| s.checkpoint.run_id == id)
                    || bucket.completed_ids.iter().any(|done| done == id)
            })
        })
    }

    fn any_checkpoint_id_in_workspace(&self, workspace_id: &str, id: &str) -> bool {
        self.find_workspace(workspace_id).is_some_and(|owners| {
            owners.iter().any(|(_, bucket)| {
                bucket.resumable.iter().any(|s| s.checkpoint.run_id == id)
                    || bucket.completed_ids.iter().any(|done| done == id)
            })
        })
    }

    fn has_paused_checkpoint_in_workspace(&self, workspace_id: &str) -> bool {
        self.find_workspace(workspace_id).is_some_and(|owners| {
            owners.iter().any(|(_, bucket)| {
                bucket
                    .resumable
                    .iter()
                    .any(|s| s.checkpoint.stop_reason == Some(StopReason::UserPaused))
            })
        })
    }

    fn has_any_resumable_in_workspace(&self, workspace_id: &str) -> bool {
        self.find_workspace(workspace_id).is_some_and(|owners| {
            owners
                .iter()
                .any(|(_, bucket)| !bucket.resumable.is_empty())
        })
    }

    fn select_evictable_workspace(&self, skip_front: bool) -> Option<usize> {
        self.by_workspace
            .iter()
            .enumerate()
            .skip(usize::from(skip_front))
            .rev()
            .find(|(_, (_, owners))| owners.iter().all(|(_, b)| b.resumable.is_empty()))
            .or_else(|| {
                self.by_workspace
                    .iter()
                    .enumerate()
                    .skip(usize::from(skip_front))
                    .rev()
                    .find(|(_, (_, owners))| {
                        !owners.iter().any(|(_, b)| {
                            b.resumable
                                .iter()
                                .any(|s| s.checkpoint.stop_reason == Some(StopReason::UserPaused))
                        })
                    })
            })
            .map(|(idx, _)| idx)
    }

    fn select_evictable_owner(
        ws_owners: &VecDeque<(Principal, OwnerCheckpoints)>,
        skip_front: bool,
    ) -> Option<usize> {
        ws_owners
            .iter()
            .enumerate()
            .skip(usize::from(skip_front))
            .rev()
            .find(|(_, (_, b))| b.resumable.is_empty())
            .or_else(|| {
                ws_owners
                    .iter()
                    .enumerate()
                    .skip(usize::from(skip_front))
                    .rev()
                    .find(|(_, (_, b))| {
                        !b.resumable
                            .iter()
                            .any(|s| s.checkpoint.stop_reason == Some(StopReason::UserPaused))
                    })
            })
            .map(|(idx, _)| idx)
    }

    fn move_workspace_front(&mut self, workspace_id: &str) -> bool {
        if let Some(ws_pos) = self
            .by_workspace
            .iter()
            .position(|(ws, _)| ws == workspace_id)
        {
            if ws_pos != 0
                && let Some(entry) = self.by_workspace.remove(ws_pos)
            {
                self.by_workspace.push_front(entry);
            }
            true
        } else {
            false
        }
    }

    fn move_owner_front(
        ws_owners: &mut VecDeque<(Principal, OwnerCheckpoints)>,
        owner: &Principal,
    ) -> bool {
        if let Some(pos) = ws_owners
            .iter()
            .position(|(existing_owner, _)| existing_owner.same_owner(owner))
        {
            if pos != 0
                && let Some(entry) = ws_owners.remove(pos)
            {
                ws_owners.push_front(entry);
            }
            true
        } else {
            false
        }
    }

    fn bucket_mut(&mut self, owner: &Principal) -> &mut OwnerCheckpoints {
        if !self.move_workspace_front(&owner.workspace_id) {
            self.by_workspace
                .push_front((owner.workspace_id.clone(), VecDeque::new()));
            while self.by_workspace.len() > MAX_CHECKPOINT_WORKSPACES {
                let victim = self
                    .select_evictable_workspace(true)
                    .unwrap_or(self.by_workspace.len() - 1);
                self.by_workspace.remove(victim);
            }
        }
        let ws_owners = &mut self.by_workspace.front_mut().unwrap().1;
        if !Self::move_owner_front(ws_owners, owner) {
            ws_owners.push_front((owner.clone(), OwnerCheckpoints::default()));
            while ws_owners.len() > MAX_CHECKPOINT_OWNERS_PER_WORKSPACE {
                let victim =
                    Self::select_evictable_owner(ws_owners, true).unwrap_or(ws_owners.len() - 1);
                ws_owners.remove(victim);
            }
        }
        &mut ws_owners.front_mut().unwrap().1
    }

    fn bucket_mut_for_tombstone(&mut self, owner: &Principal) -> Option<&mut OwnerCheckpoints> {
        if !self.move_workspace_front(&owner.workspace_id) {
            if self.by_workspace.len() >= MAX_CHECKPOINT_WORKSPACES {
                let victim = self.select_evictable_workspace(false)?;
                self.by_workspace.remove(victim);
            }
            self.by_workspace
                .push_front((owner.workspace_id.clone(), VecDeque::new()));
        }
        let ws_owners = &mut self.by_workspace.front_mut().unwrap().1;
        if !Self::move_owner_front(ws_owners, owner) {
            if ws_owners.len() >= MAX_CHECKPOINT_OWNERS_PER_WORKSPACE {
                let victim = Self::select_evictable_owner(ws_owners, false)?;
                ws_owners.remove(victim);
            }
            ws_owners.push_front((owner.clone(), OwnerCheckpoints::default()));
        }
        Some(&mut ws_owners.front_mut().unwrap().1)
    }

    fn push_resumable(bucket: &mut OwnerCheckpoints, entry: StoredCheckpoint) {
        bucket
            .resumable
            .retain(|existing| existing.checkpoint.run_id != entry.checkpoint.run_id);
        bucket.resumable.push_front(entry);
        while bucket.resumable.len() > CHECKPOINT_HISTORY_PER_OWNER {
            if let Some(pos) = bucket
                .resumable
                .iter()
                .rposition(|s| s.checkpoint.stop_reason != Some(StopReason::UserPaused))
            {
                bucket.resumable.remove(pos);
            } else {
                bucket.resumable.pop_back();
            }
        }
    }

    fn push_completed_id(bucket: &mut OwnerCheckpoints, run_id: String) {
        bucket
            .resumable
            .retain(|existing| existing.checkpoint.run_id != run_id);
        bucket.completed_ids.retain(|done| done != &run_id);
        bucket.completed_ids.push_front(run_id);
        bucket
            .completed_ids
            .truncate(COMPLETED_TOMBSTONE_LIMIT_PER_OWNER);
    }
}

pub(crate) struct ReservedRunId {
    id: String,
    store: Arc<Mutex<CheckpointStore>>,
}

impl ReservedRunId {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
}

impl Drop for ReservedRunId {
    fn drop(&mut self) {
        if let Ok(mut store) = self.store.lock() {
            store.active_ids.remove(&self.id);
        }
    }
}

pub struct StarfallBrain {
    pub config: BrainConfig,
    host: Arc<dyn OsBackend>,
    backend: PolicyBackend,
    perception: Mutex<PerceptionEngine>,
    gate: SafetyGate,
    pub killswitch: Arc<KillSwitch>,
    pause_requested: AtomicBool,
    wake: Notify,
    registry: EngineRegistry,
    sink: Option<Arc<dyn ReceiptSink>>,
    secret_filler: Arc<dyn SecretFiller>,
    surface_policy: Arc<dyn SurfacePolicy>,
    latch_store: Option<(Arc<dyn LatchStore>, String)>,
    confirmations: Arc<Mutex<Option<ConfirmBroker>>>,
    checkpoints: Arc<Mutex<CheckpointStore>>,
    events: broadcast::Sender<SessionEvent>,
    scoped_events: broadcast::Sender<(Option<Principal>, SessionEvent)>,
    active: Arc<tokio::sync::Mutex<()>>,
    active_cli: Arc<AtomicUsize>,
    dispatch: Mutex<()>,
    completion_gate: Option<CompletionGate>,
    display_locks: DisplayLockTable,
    computer_id: String,
    display_id: u32,
    shell: Option<Arc<dyn ShellExecutor>>,
    browser: Option<Arc<dyn BrowserExecutor>>,
    role_plan: Option<RolePlan>,
    skills: SkillCache,
    memo: MemoStore,
    overlay: OverlayHandle,
    human_inputs: HumanInputBroker,
    dispatch_shield: Option<Arc<dyn DispatchShield>>,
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
    parent_checkpoint: Option<(Principal, String)>,
    confirmations: Arc<Mutex<Option<ConfirmBroker>>>,
    _permit: OwnedMutexGuard<()>,
    _reserved_id: ReservedRunId,
    pub progress: watch::Sender<TaskRunStatus>,
    pub steering: mpsc::Sender<Steering>,
    guidance: mpsc::Receiver<Steering>,
    intent: RunIntent,
    budget: AdaptiveBudget,
    confirmed_steps: Vec<String>,
    notes: Vec<String>,
    last_tree_hash: Option<String>,
    resume_banner: Option<String>,
    overlay: OverlayHandle,
    step_profile: StepProfile,
}

impl Run {
    fn snapshot_checkpoint(&self) -> RunCheckpoint {
        RunCheckpoint {
            run_id: self.status.run_id.clone(),
            task: self.request.task.clone(),
            mode: self.status.mode,
            engine: self.status.engine.clone(),
            model: self.request.model.clone(),
            target_app: self.request.target_app.clone(),
            turn: self.status.turn,
            allocated_turns: self.budget.allocated_turns,
            hard_max_turns: self.budget.hard_max_turns,
            commands_executed: self.status.commands_executed,
            tokens_used: self.budget.context_tokens_used,
            max_context_tokens: self.budget.max_context_tokens,
            confirmed_steps: self.confirmed_steps.clone(),
            notes: self.notes.clone(),
            last_tree_hash: self.last_tree_hash.clone(),
            stop_reason: self.status.stop_reason,
            step_profile: self.step_profile,
            computer_id: self.request.computer_id.clone(),
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(broker) = self.confirmations.lock().unwrap().take() {
            broker.cancel_all();
        }
        if let Some(backend) = self.cleanup.take() {
            let _ = backend.release_all();
        }
        self.overlay.hide();
    }
}

struct Observation {
    tree: UiTreeSnapshot,
    windows: Vec<WindowSummary>,
    packet: PerceptionPacket,
    text: String,
    observe_us: u64,
    diff_us: u64,
    fallback_note: Option<String>,
    image_bounds: Option<Rect>,
    frame_size: Option<[u32; 2]>,
    som_marks: Vec<SomMark>,
    som_legend: Option<String>,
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
    steered: bool,
    repaired: bool,
    respawned: bool,
    turn_limit_strikes: u8,
    replay_guard: bool,
    transient_retries: u32,
    max_transient_retries: u32,
    retry_limit_hit: bool,
    confirmed: Vec<String>,
    step_log: Vec<String>,
    mutation_sigs: VecDeque<String>,
    resume_banner: Option<String>,
}

impl Recovery {
    fn from_run(run: &Run, max_transient_retries: u32) -> Self {
        Self {
            steered: false,
            repaired: false,
            respawned: false,
            turn_limit_strikes: 0,
            replay_guard: false,
            transient_retries: 0,
            max_transient_retries,
            retry_limit_hit: false,
            confirmed: run.confirmed_steps.clone(),
            step_log: Vec::new(),
            mutation_sigs: VecDeque::new(),
            resume_banner: run.resume_banner.clone(),
        }
    }

    fn record(&mut self, cmd: &ActionCommand) {
        push_bounded_step(&mut self.confirmed, format_step(cmd));
        if cmd.is_mutating() {
            let sig = command_signature(cmd);
            if !self.mutation_sigs.iter().any(|s| s == &sig) {
                self.mutation_sigs.push_back(sig);
                if self.mutation_sigs.len() > MAX_MUTATION_SIGS {
                    self.mutation_sigs.pop_front();
                }
            }
        }
    }

    fn seen_mutation(&self, cmd: &ActionCommand) -> bool {
        cmd.is_mutating() && {
            let sig = command_signature(cmd);
            self.mutation_sigs.iter().any(|s| s == &sig)
        }
    }

    fn push_log(&mut self, entry: String) {
        if self.step_log.last().is_some_and(|last| last == &entry) {
            return;
        }
        self.step_log.push(entry);
        if self.step_log.len() > MAX_STEP_LOG {
            let drop_n = self.step_log.len() - MAX_STEP_LOG;
            self.step_log.drain(..drop_n);
        }
    }

    fn build_prompt(
        &self,
        req: &TaskRunRequest,
        manifest: &EngineManifest,
        dry_run: bool,
    ) -> String {
        let mut prompt = req.task.clone();
        if self.steered
            && !dry_run
            && !self.confirmed.is_empty()
            && !matches!(manifest.transport, EngineTransport::BuiltinDemo)
        {
            prompt.push_str("\nDo not repeat already executed actions. Confirmed: ");
            prompt.push_str(&self.confirmed.join("; "));
        }
        prompt
    }

    fn append_confirmed(&self, prompt: &mut String) {
        if !self.confirmed.is_empty()
            && !prompt.contains("\nDo not repeat already executed actions.")
        {
            prompt.push_str("\nDo not repeat already executed actions. Confirmed: ");
            prompt.push_str(&self.confirmed.join("; "));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn respawn_session(
        &self,
        brain: &StarfallBrain,
        session: &mut EngineSession,
        manifest: &EngineManifest,
        req: &TaskRunRequest,
        active_target: Option<&str>,
        tree: &mut UiTreeSnapshot,
        image: &mut Option<EngineImage<'_>>,
        prompt: &mut String,
        dry_run: bool,
    ) -> Result<()> {
        let fresh = normalize_and_hash(
            brain
                .backend
                .capture_tree(active_target, 1500)
                .or_else(|_| brain.backend.capture_tree(None, 1500))?,
        );
        if active_target.is_some() {
            ensure!(
                fresh.app_pid == tree.app_pid,
                "Target changed during recovery"
            );
        }
        *tree = fresh;
        *image = None;
        if !dry_run {
            self.append_confirmed(prompt);
        }
        *session = EngineSession::new(manifest, req.model.as_deref())?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_plan_error(
        &mut self,
        brain: &StarfallBrain,
        session: &mut EngineSession,
        manifest: &EngineManifest,
        req: &TaskRunRequest,
        active_target: Option<&str>,
        tree: &mut UiTreeSnapshot,
        image: &mut Option<EngineImage<'_>>,
        prompt: &mut String,
        dry_run: bool,
        notes: &[String],
        error: anyhow::Error,
    ) -> Result<()> {
        if brain.is_interrupted() {
            return Err(error);
        }
        match error.downcast_ref::<EngineError>().map(|e| e.kind) {
            Some(EngineErrorKind::TurnLimit) if self.turn_limit_strikes == 0 => {
                self.turn_limit_strikes = 1;
                self.replay_guard = true;
                self.append_confirmed(prompt);
                prompt.push_str(TOOLLESS_REMINDER);
                Ok(())
            }
            Some(EngineErrorKind::TurnLimit) if self.turn_limit_strikes == 1 => {
                self.turn_limit_strikes = 2;
                if !notes.is_empty() {
                    prompt.push_str("\nNotes: ");
                    prompt.push_str(&notes.join(" | "));
                }
                self.respawn_session(
                    brain,
                    session,
                    manifest,
                    req,
                    active_target,
                    tree,
                    image,
                    prompt,
                    dry_run,
                )
            }
            Some(EngineErrorKind::TurnLimit) => {
                self.retry_limit_hit = true;
                Err(EngineError::new(EngineErrorKind::TurnLimit, TURN_LIMIT_FAILURE, false).into())
            }
            Some(EngineErrorKind::MalformedOutput) if !self.repaired => {
                self.repaired = true;
                prompt.push_str(
                    "\nPrevious response had no valid action lines. Reply with action lines only.",
                );
                Ok(())
            }
            Some(EngineErrorKind::TransportClosed | EngineErrorKind::ProcessExited)
                if !self.respawned =>
            {
                self.respawned = true;
                self.respawn_session(
                    brain,
                    session,
                    manifest,
                    req,
                    active_target,
                    tree,
                    image,
                    prompt,
                    dry_run,
                )
            }
            Some(EngineErrorKind::RateLimited | EngineErrorKind::Timeout)
                if self.transient_retries < self.max_transient_retries =>
            {
                self.transient_retries = self.transient_retries.saturating_add(1);
                let delay = Duration::from_millis(50 * u64::from(self.transient_retries));
                tokio::select! {
                    biased;
                    _ = brain.interrupted() => return Err(error),
                    _ = tokio::time::sleep(delay) => {}
                }
                if !matches!(
                    manifest.transport,
                    EngineTransport::DirectHttp | EngineTransport::BuiltinDemo
                ) {
                    self.respawn_session(
                        brain,
                        session,
                        manifest,
                        req,
                        active_target,
                        tree,
                        image,
                        prompt,
                        dry_run,
                    )?;
                }
                Ok(())
            }
            Some(
                EngineErrorKind::MalformedOutput
                | EngineErrorKind::TransportClosed
                | EngineErrorKind::ProcessExited
                | EngineErrorKind::RateLimited
                | EngineErrorKind::Timeout,
            ) => {
                self.retry_limit_hit = true;
                Err(error)
            }
            _ => Err(error),
        }
    }
}

fn display_rect_to_pixels(rect: Rect, frame: &RawFrame) -> Option<Rect> {
    let d = &frame.display;
    if d.width_pt <= 0.0 || d.height_pt <= 0.0 || frame.width == 0 || frame.height == 0 {
        return None;
    }
    let sx = f64::from(frame.width) / f64::from(d.width_pt);
    let sy = f64::from(frame.height) / f64::from(d.height_pt);
    let x0 = ((f64::from(rect.x) - f64::from(d.origin_x)) * sx)
        .floor()
        .clamp(0.0, f64::from(frame.width)) as i32;
    let y0 = ((f64::from(rect.y) - f64::from(d.origin_y)) * sy)
        .floor()
        .clamp(0.0, f64::from(frame.height)) as i32;
    let x1 = ((f64::from(rect.x) + f64::from(rect.w) - f64::from(d.origin_x)) * sx)
        .ceil()
        .clamp(0.0, f64::from(frame.width)) as i32;
    let y1 = ((f64::from(rect.y) + f64::from(rect.h) - f64::from(d.origin_y)) * sy)
        .ceil()
        .clamp(0.0, f64::from(frame.height)) as i32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32))
}

fn pixels_to_display_rect(tile_px: Rect, frame: &RawFrame) -> Option<Rect> {
    let d = &frame.display;
    if d.width_pt <= 0.0 || d.height_pt <= 0.0 || frame.width == 0 || frame.height == 0 {
        return None;
    }
    if tile_px.x == 0 && tile_px.y == 0 && tile_px.w == frame.width && tile_px.h == frame.height {
        return None;
    }
    let sx = f64::from(d.width_pt) / f64::from(frame.width);
    let sy = f64::from(d.height_pt) / f64::from(frame.height);
    let x = d.origin_x + (f64::from(tile_px.x) * sx).round() as i32;
    let y = d.origin_y + (f64::from(tile_px.y) * sy).round() as i32;
    let w = (f64::from(tile_px.w) * sx).round().max(1.0) as u32;
    let h = (f64::from(tile_px.h) * sy).round().max(1.0) as u32;
    Some(Rect::new(x, y, w, h))
}

fn format_node_choices(nodes: &[UiNode]) -> String {
    nodes
        .iter()
        .take(5)
        .map(|n| {
            format!(
                "{} {} {:?} [{},{},{},{}]",
                n.ref_id,
                n.role.short_tag(),
                n.name,
                n.bounds.x,
                n.bounds.y,
                n.bounds.w,
                n.bounds.h
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn probe_changed(base: &Option<WindowProbe>, live: &Option<WindowProbe>) -> bool {
    match (base, live) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

fn coord_point(cmd: &ActionCommand) -> Option<Point> {
    match *cmd {
        ActionCommand::Click { x, y, .. }
        | ActionCommand::DoubleClick { x, y }
        | ActionCommand::Scroll { x, y, .. } => Some(Point { x, y }),
        _ => None,
    }
}

fn display_rect_for(tree: &UiTreeSnapshot) -> Rect {
    let d = &tree.display;
    Rect::new(
        d.origin_x,
        d.origin_y,
        d.width_pt.round().max(1.0) as u32,
        d.height_pt.round().max(1.0) as u32,
    )
}

fn active_window_rect(tree: &UiTreeSnapshot, windows: &[WindowSummary]) -> Option<Rect> {
    windows
        .iter()
        .find(|w| w.is_target && w.bounds.area() > 0)
        .or_else(|| {
            windows
                .iter()
                .find(|w| w.pid == tree.app_pid && w.bounds.area() > 0)
        })
        .map(|w| w.bounds)
}

fn action_target_rect(cmd: &ActionCommand, tree: &UiTreeSnapshot) -> Option<Rect> {
    match cmd {
        ActionCommand::ClickRef { target_ref, .. }
        | ActionCommand::TypeRef { target_ref, .. }
        | ActionCommand::PasteRef { target_ref, .. }
        | ActionCommand::FocusRef { target_ref } => tree
            .nodes
            .iter()
            .find(|n| n.ref_id == *target_ref && n.bounds.area() > 0)
            .map(|n| n.bounds),
        ActionCommand::Click { x, y, .. }
        | ActionCommand::DoubleClick { x, y }
        | ActionCommand::Scroll { x, y, .. } => Some(Rect::new(
            x.saturating_sub(22),
            y.saturating_sub(22),
            44,
            44,
        )),
        ActionCommand::Drag { x1, y1, x2, y2 } => {
            let x0 = (*x1).min(*x2).saturating_sub(12);
            let y0 = (*y1).min(*y2).saturating_sub(12);
            let xe = (*x1).max(*x2).saturating_add(12);
            let ye = (*y1).max(*y2).saturating_add(12);
            Some(Rect::new(
                x0,
                y0,
                xe.abs_diff(x0).max(24),
                ye.abs_diff(y0).max(24),
            ))
        }
        ActionCommand::Inspect { rect } => Some(*rect),
        _ => None,
    }
}

fn action_cursor_point(
    cmd: &ActionCommand,
    target: Option<Rect>,
    window: Option<Rect>,
) -> Option<Point> {
    match cmd {
        ActionCommand::Click { x, y, .. }
        | ActionCommand::DoubleClick { x, y }
        | ActionCommand::Scroll { x, y, .. } => Some(Point { x: *x, y: *y }),
        ActionCommand::Drag { x2, y2, .. } => Some(Point { x: *x2, y: *y2 }),
        _ => target
            .map(Rect::center)
            .or_else(|| window.map(Rect::center)),
    }
}

fn action_is_click(cmd: &ActionCommand) -> bool {
    matches!(
        cmd,
        ActionCommand::Click { .. }
            | ActionCommand::DoubleClick { .. }
            | ActionCommand::ClickRef { .. }
            | ActionCommand::ClickTarget { .. }
    )
}

fn near_rect(a: Rect, b: Rect, tol: i32) -> bool {
    (a.x - b.x).abs() <= tol
        && (a.y - b.y).abs() <= tol
        && a.w.abs_diff(b.w) <= tol as u32
        && a.h.abs_diff(b.h) <= tol as u32
}

fn same_confirmed_identity(live: &UiNode, expected: &UiNode) -> bool {
    live.enabled
        && live.secure == expected.secure
        && live.role == expected.role
        && live.name == expected.name
}

fn same_confirmed_node(live: &UiNode, expected: &UiNode) -> bool {
    same_confirmed_identity(live, expected) && near_rect(live.bounds, expected.bounds, 24)
}

fn rebind_command_ref(cmd: &ActionCommand, new_ref: String) -> ActionCommand {
    match cmd {
        ActionCommand::ClickRef { button, count, .. } => ActionCommand::ClickRef {
            target_ref: new_ref,
            button: *button,
            count: *count,
        },
        ActionCommand::TypeRef { text, .. } => ActionCommand::TypeRef {
            target_ref: new_ref,
            text: text.clone(),
        },
        ActionCommand::PasteRef { text, .. } => ActionCommand::PasteRef {
            target_ref: new_ref,
            text: text.clone(),
        },
        ActionCommand::FocusRef { .. } => ActionCommand::FocusRef {
            target_ref: new_ref,
        },
        other => other.clone(),
    }
}

fn strip_unread_prefix(title: &str) -> &str {
    let trimmed = title.trim();
    if let Some(rest) = trimmed.strip_prefix('(')
        && let Some((digits, tail)) = rest.split_once(')')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'+')
    {
        return tail.trim_start();
    }
    trimmed
}

fn deepest_enabled_node_at(tree: &UiTreeSnapshot, x: i32, y: i32) -> Option<&UiNode> {
    tree.nodes
        .iter()
        .filter(|n| n.enabled && n.bounds.area() > 0 && n.bounds.contains(Point { x, y }))
        .min_by_key(|n| n.bounds.area())
}

pub(crate) fn rebind_confirmed_target(
    before: &UiTreeSnapshot,
    after: &UiTreeSnapshot,
    cmd: &ActionCommand,
) -> std::result::Result<ActionCommand, String> {
    if matches!(cmd, ActionCommand::Shell { .. }) {
        return Ok(cmd.clone());
    }
    if after.app_pid != before.app_pid {
        return Err(format!(
            "app pid changed ({} -> {})",
            before.app_pid, after.app_pid
        ));
    }
    if after.hash == before.hash {
        return Ok(cmd.clone());
    }
    if let Some(ref_id) = cmd.target_ref() {
        let Some(expected) = before.nodes.iter().find(|n| n.ref_id == ref_id) else {
            return Err(format!("missing confirmed ref {ref_id} in prior snapshot"));
        };
        if let Some(live) = after.nodes.iter().find(|n| n.ref_id == ref_id)
            && same_confirmed_node(live, expected)
        {
            return Ok(cmd.clone());
        }
        let near: Vec<&UiNode> = after
            .nodes
            .iter()
            .filter(|live| same_confirmed_node(live, expected))
            .collect();
        if near.len() == 1 {
            return Ok(rebind_command_ref(cmd, near[0].ref_id.clone()));
        }
        if !expected.name.trim().is_empty() {
            let unique_named: Vec<&UiNode> = after
                .nodes
                .iter()
                .filter(|live| same_confirmed_identity(live, expected))
                .collect();
            if unique_named.len() == 1 {
                return Ok(rebind_command_ref(cmd, unique_named[0].ref_id.clone()));
            }
            return Err(format!(
                "ref {ref_id} ({:?} {:?}) matched {} near / {} named nodes after confirmation",
                expected.role,
                expected.name,
                near.len(),
                unique_named.len()
            ));
        }
        return Err(format!(
            "ref {ref_id} ({:?}) matched {} near nodes after confirmation",
            expected.role,
            near.len()
        ));
    }
    if strip_unread_prefix(&after.window_title) != strip_unread_prefix(&before.window_title) {
        return Err(format!(
            "window title changed ({:?} -> {:?})",
            before.window_title, after.window_title
        ));
    }
    let coord = match cmd {
        ActionCommand::Click { x, y, .. } | ActionCommand::DoubleClick { x, y } => Some((*x, *y)),
        ActionCommand::Drag { x1, y1, .. } => Some((*x1, *y1)),
        _ => None,
    };
    if let Some((x, y)) = coord
        && let Some(prev) = deepest_enabled_node_at(before, x, y)
    {
        let Some(next) = deepest_enabled_node_at(after, x, y) else {
            return Err(format!("node at ({x},{y}) vanished after confirmation"));
        };
        if next.role != prev.role || next.name != prev.name || next.secure != prev.secure {
            return Err(format!(
                "node at ({x},{y}) changed ({:?} {:?} -> {:?} {:?})",
                prev.role, prev.name, next.role, next.name
            ));
        }
    }
    Ok(cmd.clone())
}

fn takes_text_target(cmd: &ActionCommand) -> bool {
    matches!(
        cmd,
        ActionCommand::TypeTarget { .. } | ActionCommand::PasteTarget { .. }
    )
}

fn bind_target(cmd: &ActionCommand, target_ref: &str) -> ActionCommand {
    let target_ref = target_ref.to_owned();
    match cmd {
        ActionCommand::ClickTarget { button, count, .. } => ActionCommand::ClickRef {
            target_ref,
            button: *button,
            count: *count,
        },
        ActionCommand::TypeTarget { text, .. } => ActionCommand::TypeRef {
            target_ref,
            text: text.clone(),
        },
        ActionCommand::PasteTarget { text, .. } => ActionCommand::PasteRef {
            target_ref,
            text: text.clone(),
        },
        ActionCommand::FocusTarget { .. } => ActionCommand::FocusRef { target_ref },
        _ => cmd.clone(),
    }
}

fn is_input(cmd: &ActionCommand) -> bool {
    cmd.is_mutating()
        || matches!(
            cmd,
            ActionCommand::Move { .. }
                | ActionCommand::Release { .. }
                | ActionCommand::ReleaseMouse
        )
}

fn action_points(
    cmd: &ActionCommand,
    tree: Option<&UiTreeSnapshot>,
    pointer: Option<Point>,
) -> Vec<Point> {
    match *cmd {
        ActionCommand::Click { x, y, .. }
        | ActionCommand::DoubleClick { x, y }
        | ActionCommand::Move { x, y }
        | ActionCommand::Scroll { x, y, .. } => vec![Point { x, y }],
        ActionCommand::Drag { x1, y1, x2, y2 } => {
            vec![Point { x: x1, y: y1 }, Point { x: x2, y: y2 }]
        }
        ActionCommand::HoldMouse { .. } | ActionCommand::ReleaseMouse => {
            pointer.into_iter().collect()
        }
        _ => tree
            .and_then(|tree| action_target_rect(cmd, tree))
            .map(Rect::center)
            .into_iter()
            .collect(),
    }
}

fn portable_target_label(
    target_ref: &str,
    tree: &UiTreeSnapshot,
    prefer_text: bool,
) -> Option<String> {
    let node = tree
        .nodes
        .iter()
        .find(|n| n.ref_id == target_ref && !n.secure && !n.name.trim().is_empty())?;
    let name = node.name.trim();
    if matches!(
        resolve_ax_target(name, tree, prefer_text),
        TargetResolution::Matched { node: matched, .. } if matched.ref_id == target_ref
    ) {
        return Some(name.to_owned());
    }
    let role_hint = match node.role {
        sf_protocol::UiRole::Button => Some("button"),
        sf_protocol::UiRole::TextField
        | sf_protocol::UiRole::TextArea
        | sf_protocol::UiRole::SearchField => Some("field"),
        sf_protocol::UiRole::Link => Some("link"),
        sf_protocol::UiRole::CheckBox => Some("checkbox"),
        sf_protocol::UiRole::MenuItem => Some("menu item"),
        sf_protocol::UiRole::Tab => Some("tab"),
        _ => None,
    }?;
    let qualified = format!("{name} {role_hint}");
    if matches!(
        resolve_ax_target(&qualified, tree, prefer_text),
        TargetResolution::Matched { node: matched, .. } if matched.ref_id == target_ref
    ) {
        Some(qualified)
    } else {
        None
    }
}

fn portable_skill_command(
    cmd: &ActionCommand,
    resolved_cmd: &ActionCommand,
    tree: &UiTreeSnapshot,
) -> ActionCommand {
    match resolved_cmd {
        ActionCommand::ClickRef {
            target_ref,
            button,
            count,
        } => {
            if let Some(target) = portable_target_label(target_ref, tree, false) {
                return ActionCommand::ClickTarget {
                    target,
                    button: *button,
                    count: *count,
                };
            }
        }
        ActionCommand::TypeRef { target_ref, text } => {
            if let Some(target) = portable_target_label(target_ref, tree, true) {
                return ActionCommand::TypeTarget {
                    target,
                    text: text.clone(),
                };
            }
        }
        ActionCommand::PasteRef { target_ref, text } => {
            if let Some(target) = portable_target_label(target_ref, tree, true) {
                return ActionCommand::PasteTarget {
                    target,
                    text: text.clone(),
                };
            }
        }
        ActionCommand::FocusRef { target_ref } => {
            if let Some(target) = portable_target_label(target_ref, tree, false) {
                return ActionCommand::FocusTarget { target };
            }
        }
        _ => {}
    }
    cmd.clone()
}

enum StepDisposition {
    Continue,
    BreakTurn,
    ReturnOk,
    AskUser { seq: u64, prompt: String },
}

struct PendingHandoff<'a>(&'a HumanInputBroker);

impl Drop for PendingHandoff<'_> {
    fn drop(&mut self) {
        self.0.cancel_all();
    }
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

async fn run_shell(shell: Arc<dyn ShellExecutor>, command: String) -> Result<StepReceipt> {
    let cancel = CancelOnDrop(Arc::default());
    let signal = cancel.0.clone();
    tokio::task::spawn_blocking(move || shell.run(&command, &signal)).await?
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
                effect_class: None,
                dispatch_outcome: None,
                timestamp_ms: 0,
            }),
        }
    }

    fn set_effect_class(&self, effect_class: Option<sf_protocol::EffectClass>) {
        self.receipt.lock().unwrap().effect_class = effect_class;
    }

    fn intent(&self, verb: &str, context: Option<(u32, u32, &str)>) {
        let mut receipt = self.receipt.lock().unwrap();
        if let Some((turn, attempt, hash)) = context {
            receipt.turn_id = format!("turn-{turn}");
            receipt.attempt_id = format!("attempt-{attempt}");
            receipt.target_hash = hash.to_owned();
        }
        receipt.seq += 1;
        receipt.phase = AuditPhase::Intent;
        receipt.command_verb = verb.into();
        receipt.timestamp_ms = now_ms();
        receipt.ok = false;
        receipt.via.clear();
        receipt.dispatch_outcome = None;
        self.sink.record(receipt.clone());
    }

    fn result(&self, outcome: &ExecOutcome) {
        let mut receipt = self.receipt.lock().unwrap();
        receipt.phase = AuditPhase::Result;
        receipt.ok = outcome.ok;
        receipt.dispatch_outcome = Some(outcome.outcome.clone());
        receipt.timestamp_ms = now_ms();
        receipt.via = match outcome.via.as_str() {
            via @ ("dry_run" | "local" | "blocked" | "release" | "hid" | "post_to_pid"
            | "open_app" | "focus_app" | "open_url" | "shell" | "browser" | "vault"
            | "secret" | "secret_refused" | "AXFocus" | "AXValue" | "AXPress"
            | "CGEventPostToPid" | "CGEventPost" | "SendInput" | "PostMessage" | "UIA") => via,
            _ => "backend",
        }
        .into();
        self.sink.record(receipt.clone());
    }
}

fn micros(start: Instant) -> u64 {
    start.elapsed().as_micros() as u64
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
            backend: PolicyBackend::new(backend.clone(), Arc::new(AllowAllSurfacePolicy)),
            host: backend,
            perception: Mutex::default(),
            gate: SafetyGate::new(),
            killswitch: Arc::new(KillSwitch::new()),
            pause_requested: AtomicBool::new(false),
            wake: Notify::new(),
            registry,
            sink: None,
            secret_filler: Arc::new(DenyAllSecretFiller),
            surface_policy: Arc::new(AllowAllSurfacePolicy),
            latch_store: None,
            confirmations: Arc::default(),
            checkpoints: Arc::default(),
            events: broadcast::channel(256).0,
            scoped_events: broadcast::channel(256).0,
            active: Arc::default(),
            active_cli: Arc::default(),
            dispatch: Mutex::default(),
            completion_gate: None,
            display_locks: DisplayLockTable::default(),
            computer_id: DEFAULT_COMPUTER_ID.into(),
            display_id: 0,
            shell: None,
            browser: None,
            role_plan: None,
            skills: SkillCache::new(),
            memo: MemoStore::new(),
            overlay: OverlayHandle::noop(),
            human_inputs: HumanInputBroker::new(),
            dispatch_shield: None,
        }
    }

    pub fn with_memo_store(mut self, memo: MemoStore) -> Self {
        self.memo = memo;
        self
    }

    pub fn memo_store(&self) -> &MemoStore {
        &self.memo
    }

    pub fn with_overlay(mut self, overlay: OverlayHandle) -> Self {
        self.overlay = overlay;
        self
    }

    pub fn with_dispatch_shield(mut self, shield: Arc<dyn DispatchShield>) -> Self {
        self.dispatch_shield = Some(shield);
        self
    }

    pub fn with_killswitch(mut self, killswitch: Arc<KillSwitch>) -> Self {
        self.killswitch = killswitch;
        self
    }

    pub fn killswitch_handle(&self) -> Arc<KillSwitch> {
        self.killswitch.clone()
    }

    pub fn with_secret_filler(mut self, filler: Arc<dyn SecretFiller>) -> Self {
        self.secret_filler = filler;
        self
    }

    pub fn with_surface_policy(mut self, policy: Arc<dyn SurfacePolicy>) -> Self {
        self.backend = PolicyBackend::new(self.host.clone(), policy.clone());
        self.surface_policy = policy;
        self
    }

    pub fn with_latch_store(
        mut self,
        store: Arc<dyn LatchStore>,
        actor_id: impl Into<String>,
    ) -> Self {
        self.latch_store = Some((store, actor_id.into()));
        self
    }

    pub fn human_inputs(&self) -> &HumanInputBroker {
        &self.human_inputs
    }

    pub fn overlay(&self) -> &OverlayHandle {
        &self.overlay
    }

    fn overlay_show(
        &self,
        tree: &UiTreeSnapshot,
        cursor: Option<Point>,
        click_ripple: bool,
        phase: OverlayPhase,
    ) {
        self.overlay
            .show_bot(display_rect_for(tree), cursor, click_ripple, None, phase);
    }

    async fn adaptive_wait(
        &self,
        ms: u64,
        allow_desktop_fallback: bool,
        active_target: Option<&str>,
        base_probe: &Option<WindowProbe>,
        before_hash: &str,
    ) -> Option<UiTreeSnapshot> {
        if ms == 0 {
            return None;
        }
        let budget_ms = if allow_desktop_fallback {
            ms.min(ADAPTIVE_WAIT_MAX_MS)
        } else {
            ms
        };
        let started = Instant::now();
        let floor_ms = budget_ms.min(ADAPTIVE_WAIT_FLOOR_MS);
        tokio::select! {
            biased;
            _ = self.interrupted() => return None,
            _ = tokio::time::sleep(Duration::from_millis(floor_ms)) => {}
        }
        if budget_ms <= ADAPTIVE_WAIT_FLOOR_MS {
            return None;
        }
        let mut settled_hash: Option<String> = None;
        let mut settled_tree: Option<UiTreeSnapshot> = None;
        while started.elapsed() < Duration::from_millis(budget_ms) {
            if self.is_interrupted() {
                break;
            }
            let live_probe = self.backend.fast_window_probe(active_target);
            let probe_diff = probe_changed(base_probe, &live_probe);
            let live_tree = self
                .backend
                .capture_tree(active_target, 1500)
                .ok()
                .map(normalize_and_hash);
            let hash_diff = live_tree.as_ref().is_some_and(|t| t.hash != before_hash);
            if probe_diff || hash_diff {
                let current_hash = live_tree
                    .as_ref()
                    .map(|t| t.hash.clone())
                    .unwrap_or_default();
                if settled_hash.as_deref() == Some(current_hash.as_str()) {
                    return live_tree.or(settled_tree);
                }
                settled_hash = Some(current_hash);
                settled_tree = live_tree;
            } else {
                settled_hash = None;
                settled_tree = None;
            }
            let remaining = Duration::from_millis(budget_ms).saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            let step = remaining.min(Duration::from_millis(ADAPTIVE_WAIT_POLL_MS));
            tokio::select! {
                biased;
                _ = self.interrupted() => break,
                _ = tokio::time::sleep(step) => {}
            }
        }
        settled_tree
    }

    pub fn with_skill_cache(mut self, skills: SkillCache) -> Self {
        self.skills = skills;
        self
    }

    pub fn skill_cache(&self) -> &SkillCache {
        &self.skills
    }

    pub fn with_completion_gate(mut self, gate: CompletionGate) -> Self {
        self.completion_gate = Some(gate);
        self
    }

    pub fn with_display_locks(mut self, locks: DisplayLockTable) -> Self {
        self.display_locks = locks;
        self
    }

    pub fn with_display(mut self, computer_id: impl Into<String>, display_id: u32) -> Self {
        self.computer_id = computer_id.into();
        self.display_id = display_id;
        self
    }

    pub fn with_shell_executor(mut self, shell: Arc<dyn ShellExecutor>) -> Self {
        self.shell = Some(shell);
        self
    }

    pub fn with_browser_executor(mut self, browser: Arc<dyn BrowserExecutor>) -> Self {
        self.browser = Some(browser);
        self
    }

    pub fn with_role_plan(mut self, plan: RolePlan) -> Self {
        self.role_plan = Some(plan);
        self
    }

    pub fn display_locks(&self) -> &DisplayLockTable {
        &self.display_locks
    }

    pub fn role_plan(&self) -> Option<RolePlan> {
        self.role_plan
            .clone()
            .or_else(|| RoleResolver::resolve_with(&self.registry.discover_all(), &self.registry))
    }

    pub fn step_profile(&self, req: &TaskRunRequest) -> Result<StepProfile> {
        let profile = classify_step_profile(&req.task, req.step_profile);
        let available = match profile {
            StepProfile::Gui => true,
            StepProfile::Browser => self.browser.is_some(),
            StepProfile::Shell => self.shell.is_some(),
        };
        if available {
            return Ok(profile);
        }
        ensure!(
            req.step_profile.is_none(),
            "No executor is configured for the requested step profile"
        );
        Ok(StepProfile::Gui)
    }

    async fn judge(
        &self,
        gate: &CompletionGate,
        task: &str,
        evidence: EvidenceBundle,
    ) -> AssessmentVerdict {
        let binding = gate
            .has_assessor()
            .then(|| self.role_plan())
            .flatten()
            .map(|plan| plan.assessor);
        let (gate, task) = (gate.clone(), task.to_owned());
        tokio::task::spawn_blocking(move || gate.assess(binding.as_ref(), &task, &evidence))
            .await
            .unwrap_or_else(|error| AssessmentVerdict {
                passed: false,
                tier: AssessmentTier::ModelAssessor,
                reason: format!("Assessor unavailable: {error}"),
                evidence: Vec::new(),
            })
    }

    async fn dispatch_profile(&self, step: ProfileStep) -> Result<StepReceipt> {
        match step {
            ProfileStep::Shell { command } => {
                let shell = self.shell.clone().context("No shell executor")?;
                run_shell(shell, command).await
            }
            ProfileStep::Browser(action) => {
                let browser = self.browser.clone().context("No browser executor")?;
                tokio::task::spawn_blocking(move || browser.perform(&action)).await?
            }
            ProfileStep::AskUser { .. } | ProfileStep::Done { .. } => {
                bail!("Step is not dispatchable")
            }
        }
    }

    pub fn with_receipt_sink(mut self, sink: Arc<dyn ReceiptSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.events.subscribe()
    }

    pub(crate) fn subscribe_scoped(
        &self,
    ) -> broadcast::Receiver<(Option<Principal>, SessionEvent)> {
        self.scoped_events.subscribe()
    }

    pub fn active_cli_processes(&self) -> usize {
        self.active_cli.load(Ordering::Relaxed)
    }

    pub(crate) fn emit_for(&self, owner: Option<Principal>, event: SessionEvent) {
        let _ = self.events.send(event.clone());
        let _ = self.scoped_events.send((owner, event));
    }

    fn emit(&self, event: SessionEvent) {
        self.emit_for(None, event);
    }

    fn status_for(&self, owner: &Principal, status: &TaskRunStatus) {
        self.emit_for(
            Some(owner.clone()),
            SessionEvent::StatusChanged {
                status: status.clone(),
            },
        );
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
        self.capture_for_run(engine, target, force, false, None)
    }

    fn capture_for_run(
        &self,
        engine: &mut PerceptionEngine,
        target: Option<&str>,
        force: bool,
        allow_desktop_fallback: bool,
        inspect_crop_pt: Option<Rect>,
    ) -> Result<Observation> {
        let start = Instant::now();
        let mut fallback_note = None;
        let mut effective_force = force || inspect_crop_pt.is_some();
        let tree = match self.backend.capture_tree(target, 1500) {
            Ok(tree) => tree,
            Err(err)
                if allow_desktop_fallback
                    && target
                        .is_some_and(|app| self.surface_policy.check_app(app).is_allowed()) =>
            {
                let name = target.unwrap_or_default();
                fallback_note = Some(format!(
                    "Target app \"{name}\" has no visible window yet ({err}); use open_app \"{name}\" to launch it."
                ));
                effective_force = true;
                self.backend.capture_tree(None, 1500)?
            }
            Err(err) => return Err(err),
        };
        let windows = sf_os::window_summaries(
            &self
                .backend
                .windows(target)
                .or_else(|_| self.backend.windows(None))?,
        );
        let needs_vision = effective_force || ax_coverage(&tree) < 0.35 || tree.nodes.is_empty();
        let frame = if needs_vision {
            match self.backend.capture(
                Some(tree.display.id),
                &self.config.exclude_bundle_ids,
                Some(&tree),
            ) {
                Ok(frame) => Some(frame),
                Err(_) if allow_desktop_fallback => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        let observe_us = micros(start);
        let diff = Instant::now();
        let frame_size = frame.as_ref().map(|f| [f.width, f.height]);
        let input = frame.as_ref().map(|f| RawFrameInput {
            bytes: &f.bgra,
            width: f.width,
            height: f.height,
            bytes_per_row: f.bytes_per_row,
            format: PixelFormat::Bgra,
            timestamp_ms: f.timestamp_ms,
        });
        let crop_override =
            if inspect_crop_pt.is_none() && allow_desktop_fallback && effective_force {
                frame
                    .as_ref()
                    .and_then(|f| active_window_crop(&tree, f.width, f.height))
            } else {
                None
            };
        let (mut packet, text) =
            engine.process_with_crop(tree.clone(), input, effective_force, crop_override)?;
        let mut som_marks = Vec::new();
        let mut som_legend = None;
        if let (Some(rect_pt), Some(f)) = (inspect_crop_pt, frame.as_ref())
            && let Some(px_rect) = display_rect_to_pixels(rect_pt, f)
            && let Ok((jpeg, bounds, encoded_size)) = encode_zoomed_crop(
                &f.bgra,
                f.width,
                f.height,
                f.bytes_per_row,
                PixelFormat::Bgra,
                px_rect,
                INSPECT_ZOOM_MAX_EDGE,
                INSPECT_ZOOM_QUALITY,
            )
        {
            packet.tier = PerceptionTier::DirtyTileVision;
            packet.tile_jpeg_b64 = Some(jpeg);
            packet.tile_bounds = Some(bounds);
            packet.tile_encoded_size = Some(encoded_size);
        } else if inspect_crop_pt.is_none()
            && allow_desktop_fallback
            && let (Some(tile_px), Some(f)) = (packet.tile_bounds, frame.as_ref())
            && let Ok(som) = encode_som_overlay(
                &f.bgra,
                f.width,
                f.height,
                f.bytes_per_row,
                PixelFormat::Bgra,
                tile_px,
                &tree,
                SOM_MAX_EDGE,
                SOM_QUALITY,
                SOM_MAX_MARKS,
            )
            && !som.marks.is_empty()
        {
            let legend = render_som_legend(&som.marks);
            packet.tile_jpeg_b64 = Some(som.jpeg_b64);
            packet.tile_bounds = Some(som.crop_bounds_px);
            packet.tile_encoded_size = Some(som.encoded_size);
            som_marks = som.marks;
            if !legend.is_empty() {
                som_legend = Some(legend);
            }
        }
        let image_bounds = match (packet.tile_bounds, frame.as_ref()) {
            (Some(tile_px), Some(f)) => pixels_to_display_rect(tile_px, f),
            _ => None,
        };
        let tree = match &packet.delta {
            UiDelta::Full(normalized) => normalized.clone(),
            _ => normalize_and_hash(tree),
        };
        Ok(Observation {
            tree,
            windows,
            packet,
            text,
            observe_us,
            diff_us: micros(diff),
            fallback_note,
            image_bounds,
            frame_size,
            som_marks,
            som_legend,
        })
    }

    async fn ground_vision_if_needed(
        &self,
        manifest: &EngineManifest,
        task: &str,
        packet: &PerceptionPacket,
        tree: &UiTreeSnapshot,
        frame_size: Option<[u32; 2]>,
    ) -> Option<String> {
        if manifest.supports_image || !needs_vision_grounding(packet, DEFAULT_VISION_AX_THRESHOLD) {
            return None;
        }
        let frame_size = frame_size?;
        let req = build_grounding_request(packet, task, DEFAULT_VISION_AX_THRESHOLD)?;
        let plan = self.role_plan()?;
        let vision_manifest = self.registry.get(&plan.vision_parser.engine_id)?;
        if !vision_manifest.supports_image {
            return None;
        }
        let mut helper =
            EngineSession::new(vision_manifest, plan.vision_parser.model_hint.as_deref()).ok()?;
        let img = EngineImage::Base64 {
            mime_type: "image/jpeg",
            data: &req.tile_jpeg_b64,
        };
        let raw = helper.turn(&req.prompt, Some(img)).await.ok()?;
        let targets = parse_grounded_targets_scaled(&raw, &req, &tree.display, frame_size, 0.5);
        let rendered = render_grounded_ir(&targets);
        (!rendered.is_empty()).then_some(rendered)
    }

    pub fn is_interrupted(&self) -> bool {
        self.killswitch.is_tripped() || self.pause_requested.load(Ordering::SeqCst)
    }

    pub fn stop(&self) -> Result<()> {
        self.killswitch.trip(KillReason::Manual);
        if let Some(broker) = self.confirmations.lock().unwrap().as_ref() {
            broker.cancel_all();
        }
        self.human_inputs.cancel_all();
        self.wake.notify_one();
        let _lock = self.dispatch.lock().unwrap();
        let released = self.backend.release_all();
        self.emit(SessionEvent::Killed {
            reason: "Manual stop".into(),
        });
        released
    }

    pub fn pause(&self) -> Result<()> {
        self.pause_requested.store(true, Ordering::SeqCst);
        if let Some(broker) = self.confirmations.lock().unwrap().as_ref() {
            broker.cancel_all();
        }
        self.human_inputs.cancel_all();
        self.wake.notify_one();
        let _lock = self.dispatch.lock().unwrap();
        self.backend.release_all()
    }

    pub fn latest_checkpoint(&self, owner: &Principal) -> Option<RunCheckpoint> {
        let guard = self.checkpoints.lock().unwrap();
        guard
            .find_owner(owner)
            .and_then(|bucket| bucket.resumable.front().map(|s| s.checkpoint.clone()))
    }

    pub fn latest_checkpoint_among(
        &self,
        owners: &[&Principal],
    ) -> Option<(Principal, RunCheckpoint)> {
        let guard = self.checkpoints.lock().unwrap();
        let mut best: Option<(u64, Principal, RunCheckpoint)> = None;
        for owner in owners {
            if let Some(bucket) = guard.find_owner(owner)
                && let Some(entry) = bucket.resumable.iter().max_by_key(|s| s.seq)
                && best.as_ref().is_none_or(|(seq, _, _)| entry.seq >= *seq)
            {
                best = Some((entry.seq, (*owner).clone(), entry.checkpoint.clone()));
            }
        }
        best.map(|(_, owner, cp)| (owner, cp))
    }

    pub fn has_paused_checkpoint_in_workspace(&self, workspace_id: &str) -> bool {
        self.checkpoints
            .lock()
            .unwrap()
            .has_paused_checkpoint_in_workspace(workspace_id)
    }

    pub fn has_any_resumable_in_workspace(&self, workspace_id: &str) -> bool {
        self.checkpoints
            .lock()
            .unwrap()
            .has_any_resumable_in_workspace(workspace_id)
    }

    pub fn checkpoint_for(&self, run_id: &str, owner: &Principal) -> Option<RunCheckpoint> {
        let guard = self.checkpoints.lock().unwrap();
        guard.find_owner(owner).and_then(|bucket| {
            bucket
                .resumable
                .iter()
                .find(|s| s.checkpoint.run_id == run_id)
                .map(|s| s.checkpoint.clone())
        })
    }

    fn stored_intent(&self, run_id: &str, owner: &Principal) -> Option<RunIntent> {
        let guard = self.checkpoints.lock().unwrap();
        guard
            .find_owner(owner)?
            .resumable
            .iter()
            .find(|s| s.checkpoint.run_id == run_id)
            .map(|s| s.intent.clone())
    }

    pub fn lookup_checkpoint(
        &self,
        run_id: Option<&str>,
        owner: &Principal,
    ) -> std::result::Result<RunCheckpoint, CheckpointError> {
        let guard = self.checkpoints.lock().unwrap();
        match run_id {
            Some(id) => {
                if let Some(bucket) = guard.find_owner(owner) {
                    if let Some(entry) = bucket.resumable.iter().find(|s| s.checkpoint.run_id == id)
                    {
                        return Ok(entry.checkpoint.clone());
                    }
                    if bucket.completed_ids.iter().any(|done| done == id) {
                        return Err(CheckpointError::AlreadyCompleted);
                    }
                }
                if guard.any_checkpoint_id_in_workspace(&owner.workspace_id, id) {
                    return Err(CheckpointError::Forbidden);
                }
                Err(CheckpointError::NotFound)
            }
            None => guard
                .find_owner(owner)
                .and_then(|bucket| bucket.resumable.front().map(|s| s.checkpoint.clone()))
                .ok_or(CheckpointError::NotFound),
        }
    }

    pub(crate) fn reserve_run_id(&self) -> ReservedRunId {
        let mut store = self.checkpoints.lock().unwrap();
        loop {
            let id = new_id();
            if !store.active_ids.contains(&id) && !store.any_checkpoint_id(&id) {
                store.active_ids.insert(id.clone());
                return ReservedRunId {
                    id,
                    store: self.checkpoints.clone(),
                };
            }
        }
    }

    #[cfg(all(test, unix))]
    pub(crate) fn active_reserved_run_ids(&self) -> usize {
        self.checkpoints.lock().unwrap().active_ids.len()
    }

    #[cfg(all(test, unix))]
    pub(crate) fn save_checkpoint(&self, owner: Principal, checkpoint: RunCheckpoint) {
        self.save_checkpoint_with_parent(owner, checkpoint, None, RunIntent::default());
    }

    pub(crate) fn save_checkpoint_with_parent(
        &self,
        owner: Principal,
        checkpoint: RunCheckpoint,
        parent: Option<(Principal, String)>,
        intent: RunIntent,
    ) {
        let mut guard = self.checkpoints.lock().unwrap();
        let seq = guard.next_seq();
        if checkpoint.stop_reason == Some(StopReason::Completed) {
            if let Some(bucket) = guard.bucket_mut_for_tombstone(&owner) {
                CheckpointStore::push_completed_id(bucket, checkpoint.run_id);
            }
        } else {
            let bucket = guard.bucket_mut(&owner);
            CheckpointStore::push_resumable(
                bucket,
                StoredCheckpoint {
                    checkpoint,
                    intent,
                    parent,
                    seq,
                },
            );
        }
    }

    pub(crate) fn mark_completed_lineage(
        &self,
        owner: Principal,
        parent: Option<(Principal, String)>,
        completed: RunCheckpoint,
    ) {
        let mut guard = self.checkpoints.lock().unwrap();
        let mut visited = HashSet::new();
        visited.insert(completed.run_id.clone());
        if let Some(bucket) = guard.bucket_mut_for_tombstone(&owner) {
            CheckpointStore::push_completed_id(bucket, completed.run_id);
        }
        let mut next = parent;
        while let Some((cur_owner, cur_id)) = next {
            if !visited.insert(cur_id.clone()) {
                break;
            }
            let Some(bucket) = guard.find_owner_mut(&cur_owner) else {
                break;
            };
            let Some(grand) = bucket
                .resumable
                .iter()
                .find(|s| s.checkpoint.run_id == cur_id)
                .map(|s| s.parent.clone())
            else {
                break;
            };
            CheckpointStore::push_completed_id(bucket, cur_id);
            next = grand;
        }
    }

    #[cfg(all(test, unix))]
    pub(crate) fn mark_completed_checkpoints(
        &self,
        owner: Principal,
        parent_run_id: Option<&str>,
        completed: RunCheckpoint,
    ) {
        let parent = parent_run_id.map(|id| (owner.clone(), id.to_owned()));
        self.mark_completed_lineage(owner, parent, completed);
    }

    async fn interrupted(&self) {
        while !self.is_interrupted() {
            tokio::select! {
                _ = self.wake.notified() => {},
                _ = tokio::time::sleep(Duration::from_millis(25)) => {},
            }
        }
    }

    pub(crate) fn prepare(
        &self,
        request: TaskRunRequest,
        action: Option<ActionCommand>,
        owner: Principal,
    ) -> Result<Run> {
        let intent = RunIntent::from_request(&request);
        self.prepare_with_parent_owner(request, action, owner, None, intent)
    }

    pub(crate) fn prepare_with_parent_owner(
        &self,
        mut request: TaskRunRequest,
        action: Option<ActionCommand>,
        owner: Principal,
        checkpoint_owner: Option<Principal>,
        mut intent: RunIntent,
    ) -> Result<Run> {
        ensure!(
            !request.task.trim().is_empty() && request.max_turns > 0,
            "Task and positive max_turns required"
        );
        if request.target_app.is_none() {
            request.target_app.clone_from(&self.config.target_app);
        }
        if request.model.is_none() {
            request.model.clone_from(&self.config.model);
        }
        let engine = match request.engine.as_deref().or(self.config.engine.as_deref()) {
            _ if action.is_some() => "local".into(),
            None | Some("auto") if self.config.allow_demo_fallback => self
                .registry
                .auto_select()
                .or_else(|| self.registry.get("demo"))
                .context("No eligible engine")?
                .id
                .clone(),
            None | Some("auto") => self
                .registry
                .auto_select()
                .filter(|m| !matches!(m.transport, EngineTransport::BuiltinDemo))
                .context("engine_not_ready")?
                .id
                .clone(),
            Some(id) => self.registry.get(id).context("Unknown engine")?.id.clone(),
        };

        let permit = self
            .active
            .clone()
            .try_lock_owned()
            .context("A task is already running")?;

        let mut confirmed_steps = Vec::new();
        let mut notes = Vec::new();
        let mut last_tree_hash = None;
        let mut resume_banner = None;
        let mut parent_checkpoint = None;
        if let Some(ref resume_id) = request.resume_run_id {
            let lookup_owner = checkpoint_owner.unwrap_or_else(|| owner.clone());
            if lookup_owner.workspace_id != owner.workspace_id {
                return Err(anyhow::Error::new(CheckpointError::Forbidden));
            }
            let cp = self
                .lookup_checkpoint(Some(resume_id), &lookup_owner)
                .map_err(anyhow::Error::new)?;
            if let Some(stored) = self.stored_intent(resume_id, &lookup_owner) {
                intent.inherit(&stored, request.task == cp.task);
            }
            request.step_profile.get_or_insert(cp.step_profile);
            request.computer_id = request.computer_id.take().or(cp.computer_id);
            confirmed_steps = cp.confirmed_steps.clone();
            notes = cp.notes.clone();
            last_tree_hash = cp.last_tree_hash.clone();
            parent_checkpoint = Some((lookup_owner, cp.run_id));
            let mut banner = format!(
                "Resuming from checkpoint (prior turns: {}, commands: {}).",
                cp.turn, cp.commands_executed
            );
            if !confirmed_steps.is_empty() {
                banner.push_str("\nAlready confirmed (do not repeat): ");
                banner.push_str(&confirmed_steps.join("; "));
            }
            if !notes.is_empty() {
                banner.push_str("\nNotes: ");
                banner.push_str(&notes.join(" | "));
            }
            resume_banner = Some(banner);
        }

        request
            .computer_id
            .get_or_insert_with(|| self.computer_id.clone());
        let step_profile = match action {
            Some(_) => StepProfile::Gui,
            None => self.step_profile(&request)?,
        };

        let hard_max = request
            .max_turns_hard
            .unwrap_or(request.max_turns)
            .clamp(1, ABSOLUTE_MAX_TURNS);
        let initial_turns = request.max_turns.clamp(1, hard_max);
        let max_context_tokens = request
            .max_context_tokens
            .unwrap_or(self.config.max_context_tokens);
        let enforce_context_limit = request.max_context_tokens.is_some()
            || self.config.max_context_tokens != DEFAULT_MAX_CONTEXT_TOKENS;
        let stagnation_limit = request
            .stagnation_limit
            .unwrap_or(self.config.stagnation_limit);
        let budget = AdaptiveBudget::new(
            initial_turns,
            hard_max,
            self.config.extension_step,
            max_context_tokens,
            stagnation_limit,
        )
        .with_context_limit_enforced(enforce_context_limit);

        if request.mode != InputMode::DryRun
            && let Some((store, actor_id)) = &self.latch_store
        {
            match store.admit(actor_id, intent.latch_message_at(now_ms()))? {
                LatchAdmit::Paused { .. } => bail!("human_takeover_paused"),
                LatchAdmit::Ended { .. } => bail!("human_takeover_ended"),
                LatchAdmit::Allow | LatchAdmit::Cleared => {}
            }
        }

        self.killswitch.reset();
        self.pause_requested.store(false, Ordering::SeqCst);
        let reserved_id = self.reserve_run_id();
        let status = TaskRunStatus {
            run_id: reserved_id.id().to_owned(),
            state: RunState::Running,
            mode: request.mode,
            engine,
            turn: 0,
            commands_executed: 0,
            tokens_used: 0,
            tokens_saved: 0,
            summary: String::new(),
            error: None,
            turn_budget: Some(budget.allocated_turns),
            hard_max_turns: Some(budget.hard_max_turns),
            extensions_used: Some(0),
            context_tokens_used: Some(0),
            max_context_tokens: Some(budget.max_context_tokens),
            stop_reason: None,
            resumable: Some(false),
        };
        let (steering, guidance) = mpsc::channel(16);
        let run = Run {
            owner,
            parent_checkpoint,
            confirmations: self.confirmations.clone(),
            progress: watch::channel(status.clone()).0,
            steering,
            guidance,
            intent,
            status,
            action,
            cleanup: Some(self.host.clone()),
            _permit: permit,
            _reserved_id: reserved_id,
            request,
            budget,
            confirmed_steps,
            notes,
            last_tree_hash,
            resume_banner,
            overlay: self.overlay.clone(),
            step_profile,
        };
        run.progress.send_replace(run.status.clone());
        self.status_for(&run.owner, &run.status);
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

    pub async fn resume_task(
        &self,
        run_id: Option<&str>,
        extra_turns: Option<u32>,
        mode_override: Option<InputMode>,
        broker: Option<ConfirmBroker>,
    ) -> Result<TaskRunStatus> {
        let owner = Principal::local("local");
        let cp = self.lookup_checkpoint(run_id, &owner)?;
        let extra = extra_turns.unwrap_or(self.config.extension_step).max(1);
        let hard_cap = extra.max(cp.hard_max_turns).min(ABSOLUTE_MAX_TURNS);
        let req = TaskRunRequest {
            task: cp.task,
            mode: mode_override.unwrap_or(cp.mode),
            engine: Some(cp.engine),
            model: cp.model,
            target_app: cp.target_app,
            max_turns: extra,
            max_turns_hard: Some(hard_cap),
            max_context_tokens: Some(cp.max_context_tokens),
            stagnation_limit: None,
            resume_run_id: Some(cp.run_id),
            computer_id: None,
            step_profile: None,
            ..Default::default()
        };
        self.run_task(req, broker).await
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
            max_turns_hard: None,
            max_context_tokens: None,
            stagnation_limit: None,
            resume_run_id: None,
            computer_id: None,
            step_profile: None,
            ..Default::default()
        };
        let run = self.prepare(request, Some(command), Principal::local("local"))?;
        Ok(self.run(run, broker).await)
    }

    pub(crate) async fn run(&self, mut run: Run, broker: Option<ConfirmBroker>) -> TaskRunStatus {
        *self.confirmations.lock().unwrap() = broker.clone();
        let mut session = None;
        let mut retry_limit_hit = false;
        let result = tokio::select! {
            biased;
            _ = self.interrupted() => Ok(()),
            result = self.execute(&mut run, broker.as_ref(), &mut session, &mut retry_limit_hit) => result,
        };
        run.guidance.close();
        if self.is_interrupted()
            && let Some(session) = session.as_mut()
        {
            let _ = session.engine.interrupt().await;
        }
        drop(session);
        let cleanup = self.backend.release_all();
        if cleanup.is_ok() {
            run.cleanup = None;
        }
        let safety_denied = run.status.stop_reason == Some(StopReason::SafetyDenied);
        let already_done = matches!(result, Ok(())) && run.status.state == RunState::Done;
        if safety_denied {
            run.status.state = RunState::Failed;
            let base_err = result.err().map(|e| e.to_string());
            run.status.error = match (base_err, cleanup.err()) {
                (Some(err), Some(ce)) => Some(format!("{err}; Input release failed: {ce}")),
                (Some(err), None) => Some(err),
                (None, Some(ce)) => Some(format!("Input release failed: {ce}")),
                (None, None) => None,
            };
        } else if already_done {
            run.status.stop_reason = Some(StopReason::Completed);
            if let Err(ce) = cleanup {
                run.status.error = Some(format!("Input release failed: {ce}"));
            }
        } else if let Err(e) = cleanup {
            run.status.state = RunState::Failed;
            run.status.stop_reason = Some(StopReason::ActionFailed);
            run.status.error = Some(format!("Input release failed: {e}"));
        } else if let Some(reason) = self.killswitch.reason() {
            run.status.state = RunState::Stopped;
            run.status.stop_reason = Some(StopReason::UserCancelled);
            run.status.summary = format!("Stopped ({reason:?})");
        } else if self.pause_requested.load(Ordering::SeqCst) {
            run.status.state = RunState::Paused;
            run.status.stop_reason = Some(StopReason::UserPaused);
            run.status.summary = "Paused by user".into();
        } else if let Err(e) = result {
            run.status.state = RunState::Failed;
            if run.status.stop_reason.is_none() {
                run.status.stop_reason = Some(if retry_limit_hit || e.is::<EngineError>() {
                    StopReason::RetryLimitReached
                } else {
                    StopReason::ActionFailed
                });
            }
            run.status.error = Some(match e.downcast_ref::<EngineError>() {
                Some(engine) if let Some(tail) = &engine.stderr_tail => {
                    format!("{}: {}", engine.message, tail.trim())
                }
                _ => e.to_string(),
            });
        }

        let can_resume = run.action.is_none()
            && !already_done
            && !safety_denied
            && run.status.state != RunState::Done
            && run.status.stop_reason != Some(StopReason::SafetyDenied);
        run.status.resumable = Some(can_resume);
        if can_resume {
            let checkpoint = run.snapshot_checkpoint();
            self.save_checkpoint_with_parent(
                run.owner.clone(),
                checkpoint.clone(),
                run.parent_checkpoint.clone(),
                run.intent.clone(),
            );
            self.emit_for(
                Some(run.owner.clone()),
                SessionEvent::CheckpointSaved { checkpoint },
            );
        } else if run.action.is_none() && run.status.state == RunState::Done {
            self.mark_completed_lineage(
                run.owner.clone(),
                run.parent_checkpoint.clone(),
                run.snapshot_checkpoint(),
            );
        }

        let status = run.status.clone();
        self.status_for(&run.owner, &status);
        run.progress.send_replace(status.clone());
        drop(run);
        status
    }

    async fn execute(
        &self,
        run: &mut Run,
        broker: Option<&ConfirmBroker>,
        session: &mut Option<TrackedSession>,
        retry_limit_hit: &mut bool,
    ) -> Result<()> {
        let mut req = run.request.clone();
        let mut intent = run.intent.clone();
        let mut active_target = req.target_app.clone();
        let manifest = if run.action.is_none() {
            Some(
                self.registry
                    .get(&run.status.engine)
                    .context("Unknown engine")?,
            )
        } else {
            None
        };
        let is_demo = matches!(
            manifest.map(|m| &m.transport),
            Some(EngineTransport::BuiltinDemo)
        );
        let allow_desktop_fallback = manifest.is_some() && !is_demo;
        let allow_inline_shell = self.shell.is_some();
        let mut perception = Box::<PerceptionEngine>::default();
        let mut ledger = TokenLedger::default();
        let audit = self
            .sink
            .as_deref()
            .map(|sink| AuditLog::new(sink, &run.owner, &run.status.run_id));
        let profile = run.step_profile;
        let ensure_session = |session: &mut Option<TrackedSession>| -> Result<()> {
            if session.is_none()
                && let Some(m) = manifest
            {
                let engine = EngineSession::new(m, req.model.as_deref())?;
                let cli = match m.transport {
                    EngineTransport::BuiltinDemo | EngineTransport::DirectHttp => None,
                    _ => {
                        self.active_cli.fetch_add(1, Ordering::Relaxed);
                        Some(ActiveCli(self.active_cli.clone()))
                    }
                };
                *session = Some(TrackedSession { engine, _cli: cli });
            }
            Ok(())
        };
        if !requires_display_lock(profile) {
            ensure_session(session)?;
            return self
                .execute_profile(run, profile, broker, session, audit.as_ref())
                .await;
        }
        let computer_id = req
            .computer_id
            .clone()
            .unwrap_or_else(|| self.computer_id.clone());
        let gate = self.completion_gate.as_ref().filter(|_| manifest.is_some());
        let mut tracker = PartialReplanTracker::new(gate.map_or(0, |gate| gate.max_replans))
            .with_prefix(run.confirmed_steps.clone());
        let mut start_hash = None;
        let mut dirty_seen = false;
        let pointer = Mutex::new(None::<Point>);
        let dispatch_action = |cmd: &ActionCommand,
                               context: Option<(u32, u32, &UiTreeSnapshot)>,
                               target: Option<&str>,
                               focused_at: Option<Point>| {
            if let Some(log) = &audit {
                log.intent(
                    cmd.verb(),
                    context.map(|(turn, attempt, tree)| (turn, attempt, tree.hash.as_str())),
                );
            }
            let tree = context.map(|(_, _, tree)| tree);
            let shield = self
                .dispatch_shield
                .as_deref()
                .filter(|_| req.mode == InputMode::Drive && is_input(cmd))
                .map(|shield| {
                    let mut points = action_points(cmd, tree, *pointer.lock().unwrap());
                    points.extend(focused_at);
                    RaisedShield::over(shield, &points)
                });
            let outcome = self
                .backend
                .execute(cmd, req.mode, tree, target)
                .unwrap_or_else(|e| ExecOutcome {
                    via: "backend".into(),
                    error: Some(e.to_string()),
                    ..Default::default()
                });
            drop(shield);
            if let Some(point) = outcome.cursor {
                *pointer.lock().unwrap() = Some(point);
            }
            if let Some(log) = &audit {
                log.result(&outcome);
            }
            outcome
        };
        let mut held = HeldState::default();
        let release_target = req.target_app.clone();
        let mut guard = HeldGuard::new(&mut held, |cmd| {
            dispatch_action(&cmd, None, release_target.as_deref(), None);
        });
        let mut last = Instant::now();
        let mut force_vision = false;
        let mut pending_inspect_crop: Option<Rect> = None;
        let mut consecutive_failures: u32 = 0;
        let mut fake_done_rejections: u32 = 0;
        let mut recovery = Recovery::from_run(run, self.config.max_transient_retries);
        let mut executed_trace: Vec<ActionCommand> = Vec::new();
        let mut entry_app_name = String::new();
        let mut last_app_name = String::new();
        let mut handed_off = false;
        let mut used_secret_fill = false;

        if allow_desktop_fallback
            && req.mode != InputMode::DryRun
            && req.resume_run_id.is_none()
            && gate.is_none()
            && let Some(cached) = self.skills.lookup_exact(&req.task)
        {
            let _display = self
                .display_locks
                .acquire_gui(&computer_id, self.display_id)
                .await;
            let mut replay_ok = true;
            let mut wrong_entry_app = false;
            let mut replayed_steps = 0u32;
            let mut switched_app = false;
            let mut had_untargeted_mutating = false;
            let mut cached_tree = self
                .backend
                .capture_tree(active_target.as_deref(), 1500)
                .or_else(|_| self.backend.capture_tree(None, 1500))
                .ok()
                .map(normalize_and_hash);
            let before_replay_hash = cached_tree.as_ref().map(|t| t.hash.clone());
            let first_bootstraps_app = cached.steps.first().is_some_and(|s| {
                matches!(
                    s,
                    ActionCommand::OpenApp { .. }
                        | ActionCommand::FocusApp { .. }
                        | ActionCommand::OpenUrl { .. }
                )
            });
            if !first_bootstraps_app {
                match cached_tree.as_ref() {
                    Some(t)
                        if cached.entry_app.is_empty()
                            || t.app_name.eq_ignore_ascii_case(&cached.entry_app) =>
                    {
                        entry_app_name = t.app_name.clone();
                    }
                    _ => {
                        replay_ok = false;
                        wrong_entry_app = true;
                    }
                }
            }
            if replay_ok {
                for step in &cached.steps {
                    if self.is_interrupted() {
                        return Ok(());
                    }
                    let is_launch_or_wait = matches!(
                        step,
                        ActionCommand::OpenApp { .. }
                            | ActionCommand::FocusApp { .. }
                            | ActionCommand::OpenUrl { .. }
                            | ActionCommand::Wait { .. }
                    );
                    if !is_launch_or_wait {
                        cached_tree = self
                            .backend
                            .capture_tree(active_target.as_deref(), 1500)
                            .or_else(|_| self.backend.capture_tree(None, 1500))
                            .ok()
                            .map(normalize_and_hash);
                        if cached_tree.is_none() {
                            replay_ok = false;
                            break;
                        }
                    }
                    let seq = u64::from(run.status.commands_executed) + 1;
                    let cached_intent = intent.user_intent(&run.request.task);
                    let pre_verdict =
                        self.gate
                            .assess_with_intent(step, cached_tree.as_ref(), &cached_intent);
                    if pre_verdict.action != SafetyAction::Allow {
                        replay_ok = false;
                        break;
                    }
                    let resolved_cmd = if let Some(label) = step.target_name() {
                        let Some(tree_ref) = cached_tree.as_ref() else {
                            replay_ok = false;
                            break;
                        };
                        let TargetResolution::Matched { node, .. } =
                            resolve_ax_target(label, tree_ref, takes_text_target(step))
                        else {
                            replay_ok = false;
                            break;
                        };
                        let mapped = bind_target(step, &node.ref_id);
                        if self
                            .gate
                            .assess_with_intent(&mapped, Some(tree_ref), &cached_intent)
                            .action
                            != SafetyAction::Allow
                        {
                            replay_ok = false;
                            break;
                        }
                        mapped
                    } else {
                        step.clone()
                    };
                    self.emit_for(
                        Some(run.owner.clone()),
                        SessionEvent::CommandPlanned {
                            seq,
                            command: step.redacted(),
                        },
                    );
                    self.emit_for(
                        Some(run.owner.clone()),
                        SessionEvent::SafetyChecked {
                            seq,
                            verdict: pre_verdict.clone(),
                        },
                    );
                    if let Some(tree_ref) = cached_tree.as_ref() {
                        let tgt = action_target_rect(&resolved_cmd, tree_ref);
                        let cursor = action_cursor_point(&resolved_cmd, tgt, None);
                        self.overlay_show(
                            tree_ref,
                            cursor,
                            action_is_click(&resolved_cmd),
                            OverlayPhase::SkillReplay,
                        );
                    }
                    let dispatch = Instant::now();
                    let outcome = {
                        let _lock = self.dispatch.lock().unwrap();
                        if self.is_interrupted() {
                            return Ok(());
                        }
                        let send = match resolved_cmd {
                            ActionCommand::Wait { .. } => &ActionCommand::Wait { ms: 0 },
                            _ => &resolved_cmd,
                        };
                        dispatch_action(
                            send,
                            cached_tree.as_ref().map(|t| (0, 1, t)),
                            active_target.as_deref(),
                            None,
                        )
                    };
                    let dispatch_us = micros(dispatch);
                    let settle = Instant::now();
                    if outcome.ok {
                        guard.track(&resolved_cmd);
                        recovery.record(step);
                        executed_trace.push(step.clone());
                        push_bounded_step(&mut run.confirmed_steps, format_step(step));
                        tracker.record_verified(format_step(step));
                        recovery.push_log(format!("OK (skill): {}", format_step_detail(step)));
                        if let ActionCommand::Wait { ms } = step {
                            tokio::time::sleep(Duration::from_millis((*ms).into())).await;
                        }
                        if let ActionCommand::OpenApp { app } | ActionCommand::FocusApp { app } =
                            step
                        {
                            switched_app = true;
                            if active_target.is_some() {
                                active_target = Some(app.clone());
                            }
                            cached_tree = None;
                            for _ in 0..SKILL_APP_SETTLE_TRIES {
                                if let Ok(live) = self.backend.capture_tree(Some(app), 1500)
                                    && !live.nodes.is_empty()
                                {
                                    cached_tree = Some(normalize_and_hash(live));
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(SKILL_APP_SETTLE_STEP_MS))
                                    .await;
                            }
                        } else if matches!(step, ActionCommand::OpenUrl { .. }) {
                            switched_app = true;
                            cached_tree = None;
                            tokio::time::sleep(Duration::from_millis(200)).await;
                        } else {
                            if step.is_mutating()
                                && step.target_name().is_none()
                                && step.target_ref().is_none()
                            {
                                had_untargeted_mutating = true;
                            }
                            cached_tree = None;
                        }
                        replayed_steps = replayed_steps.saturating_add(1);
                        run.status.commands_executed += 1;
                        run.progress.send_replace(run.status.clone());
                    }
                    let telemetry = ActionTelemetry {
                        seq,
                        command_verb: step.verb().into(),
                        via: outcome.via.clone(),
                        observe_us: 0,
                        diff_us: 0,
                        infer_us: 0,
                        safety_us: pre_verdict.elapsed_us,
                        dispatch_us,
                        settle_us: micros(settle),
                        tokens_used: 0,
                        tokens_saved: sf_perception::FREEFALL_TOKENS_PER_TURN,
                    };
                    self.emit_for(
                        Some(run.owner.clone()),
                        SessionEvent::CommandExecuted {
                            seq,
                            ok: outcome.ok,
                            via: outcome.via,
                            error: outcome.error.clone(),
                            observed: outcome.observed,
                            telemetry,
                        },
                    );
                    if !outcome.ok {
                        replay_ok = false;
                        break;
                    }
                }
            }
            if replay_ok && replayed_steps > 0 {
                let after_tree = self
                    .backend
                    .capture_tree(active_target.as_deref(), 1500)
                    .or_else(|_| self.backend.capture_tree(None, 1500))
                    .ok()
                    .map(normalize_and_hash);
                let post_verified = after_tree.as_ref().is_some_and(|after| {
                    let app_ok = cached.app_name.is_empty()
                        || after.app_name.eq_ignore_ascii_case(&cached.app_name);
                    let changed_ok = switched_app
                        || !had_untargeted_mutating
                        || before_replay_hash
                            .as_deref()
                            .is_some_and(|before| before != after.hash);
                    app_ok && changed_ok
                });
                if post_verified {
                    if let Some(after) = after_tree.as_ref() {
                        last_app_name = after.app_name.clone();
                    } else if !cached.app_name.is_empty() {
                        last_app_name = cached.app_name.clone();
                    }
                    if let Err(error) = self.skills.record_success_with_entry(
                        &req.task,
                        &entry_app_name,
                        &last_app_name,
                        &executed_trace,
                    ) {
                        self.note_store_error(run, "Skill", error);
                    }
                    run.status.state = RunState::Done;
                    run.status.stop_reason = Some(StopReason::Completed);
                    run.status.resumable = Some(false);
                    run.status.summary =
                        format!("Replayed verified skill ({replayed_steps} steps, 0 LLM tokens)");
                    return Ok(());
                }
            }
            if !wrong_entry_app && let Err(error) = self.skills.invalidate_task(&req.task) {
                self.note_store_error(run, "Skill removal", error);
            }
            if replayed_steps > 0 {
                recovery.steered = true;
            }
            force_vision = true;
        }
        ensure_session(session)?;
        let mut turn: u32 = 0;
        loop {
            turn = turn.saturating_add(1);
            if self.is_interrupted() {
                return Ok(());
            }
            let _display = self
                .display_locks
                .acquire_gui(&computer_id, self.display_id)
                .await;
            run.status.turn = turn;
            let inspect_crop = pending_inspect_crop.take();
            let obs = self.capture_for_run(
                &mut perception,
                active_target.as_deref(),
                force_vision,
                allow_desktop_fallback,
                inspect_crop,
            )?;
            force_vision = false;
            if let Some(note) = obs.fallback_note {
                recovery.push_log(note);
            }
            let packet = obs.packet;
            let used = packet.estimated_tokens;
            let saved = sf_perception::FREEFALL_TOKENS_PER_TURN.saturating_sub(used);
            ledger.record_turn(used, last.elapsed().as_millis() as u64);
            last = Instant::now();
            run.status.tokens_used = ledger.starfall_tokens;
            run.status.tokens_saved = ledger.tokens_saved();

            let before_turn_hash = obs.tree.hash.clone();
            let mut ui_changed = match run.last_tree_hash.as_deref() {
                Some(prev) => prev != before_turn_hash,
                None => false,
            };
            run.last_tree_hash = Some(before_turn_hash.clone());
            let start_hash = start_hash
                .get_or_insert_with(|| before_turn_hash.clone())
                .clone();
            dirty_seen |= turn > 1 && !packet.dirty_rects.is_empty();

            let turn_ctx_tokens = used.max(estimate_text_tokens(&obs.text).min(2_400));
            let ctx_exceeded = run.budget.record_context_tokens(turn_ctx_tokens);
            run.status.context_tokens_used = Some(run.budget.context_tokens_used);
            if run.budget.should_compact_history() {
                compact_steps(&mut run.confirmed_steps, COMPACT_KEEP_STEPS);
                compact_steps(&mut recovery.confirmed, COMPACT_KEEP_STEPS);
            }

            self.emit_for(
                Some(run.owner.clone()),
                SessionEvent::Perception {
                    tier: packet.tier,
                    ax_coverage: packet.ax_coverage,
                    tokens_used: used,
                    tokens_saved: saved,
                    dirty_rects: packet.dirty_rects.clone(),
                },
            );
            if self.is_interrupted() {
                return Ok(());
            }
            if ctx_exceeded && session.is_some() {
                run.status.state = RunState::Stopped;
                run.status.stop_reason = Some(StopReason::ContextLimitReached);
                run.status.summary = "Context limit reached".into();
                return Ok(());
            }

            let mut tree = obs.tree;
            let windows = obs.windows;
            let mut som_marks = obs.som_marks;
            let som_legend = obs.som_legend;
            let mut window_rect = active_window_rect(&tree, &windows);
            if !tree.app_name.is_empty() {
                if entry_app_name.is_empty() {
                    entry_app_name = tree.app_name.clone();
                }
                last_app_name = tree.app_name.clone();
            }
            let mut last_cursor: Option<Point> = window_rect.map(Rect::center);
            self.overlay_show(&tree, last_cursor, false, OverlayPhase::Thinking);
            while let Ok(steering) = run.guidance.try_recv() {
                intent.steer(&req.task, &steering, is_demo);
                run.intent.clone_from(&intent);
                let note = steering.note;
                push_bounded_note(&mut run.notes, &note);
                if req.mode != InputMode::DryRun
                    && let Err(error) = self.memo.add(
                        MemoKind::Steer,
                        &note,
                        false,
                        (!tree.app_name.is_empty()).then_some(tree.app_name.as_str()),
                    )
                {
                    self.note_store_error(run, "Steer memo", error);
                }
                recovery.steered = true;
                if is_demo {
                    req.task = note;
                } else {
                    req.task.push_str("\n[Live Steering Instruction]\n");
                    req.task.push_str(&note);
                }
            }
            let vision_grounded = if let Some(m) = manifest {
                self.ground_vision_if_needed(m, &req.task, &packet, &tree, obs.frame_size)
                    .await
            } else {
                None
            };
            let grounded_ir = match (som_legend, vision_grounded) {
                (Some(som), Some(vis)) => Some(format!("{som}\n{vis}")),
                (Some(som), None) => Some(som),
                (None, Some(vis)) => Some(vis),
                (None, None) => None,
            };
            let app_hints = allow_desktop_fallback
                .then(|| self.skills.format_app_hints(&tree.app_name))
                .flatten();
            let mut base_probe = self.backend.fast_window_probe(active_target.as_deref());
            let mut had_inspect = false;
            let mut had_mutating = false;
            let mut turn_signatures = Vec::new();
            let mut attempt: u32 = 1;
            let mut prompt_override: Option<String> = None;
            let mut image_override: Option<Option<EngineImage<'_>>> = None;
            let mut handoff = None;

            loop {
                let infer = Instant::now();
                let mut cost = TurnCost {
                    observe_us: obs.observe_us,
                    diff_us: obs.diff_us,
                    infer_us: 0,
                    tokens_used: used,
                    tokens_saved: saved,
                };
                let (tx, mut rx) = mpsc::unbounded_channel::<ActionCommand>();
                let dry_run = req.mode == InputMode::DryRun;
                let has_session = session.is_some();
                let mut had_any_cmd = false;

                let plan_tree = tree.clone();
                let confirmed_snap = recovery.confirmed.clone();
                let step_log_snap = recovery.step_log.clone();
                let resume_snap = recovery.resume_banner.clone();
                let delta_is_full = turn == 1
                    || attempt > 1
                    || matches!(packet.delta, UiDelta::Full(_))
                    || recovery.steered
                    || recovery.respawned
                    || recovery.resume_banner.is_some();
                let mut prompt_text = match prompt_override.take() {
                    Some(p) => p,
                    None => match manifest {
                        Some(m) => recovery.build_prompt(&req, m, dry_run),
                        None => req.task.clone(),
                    },
                };
                let mut img_opt = match image_override.take() {
                    Some(img) => img,
                    None => packet
                        .tile_jpeg_b64
                        .as_deref()
                        .filter(|_| manifest.is_some_and(|m| m.supports_image))
                        .map(|data| EngineImage::Base64 {
                            mime_type: "image/jpeg",
                            data,
                        }),
                };

                let local_action = if !has_session {
                    Some(run.action.take().context("Missing action")?)
                } else {
                    None
                };

                let memo_snap = allow_desktop_fallback
                    .then(|| self.memo.format_prompt_context())
                    .flatten();
                let (cancel_tx, cancel_rx) = watch::channel(false);
                let (consume_result, plan_res, drain_timed_out) = {
                    let plan_fut = async {
                        if let Some(tracked) = session.as_mut() {
                            tracked.engine.set_memo_context(memo_snap);
                            let ctx = PlanContext {
                                task: &prompt_text,
                                tree: &plan_tree,
                                windows: &windows,
                                image: img_opt,
                                dry_run,
                                confirmed: &confirmed_snap,
                                step_log: &step_log_snap,
                                allow_shell: allow_inline_shell,
                                turn,
                                delta_text: Some(obs.text.as_str()),
                                delta_is_full,
                                resume_context: resume_snap.as_deref(),
                                image_bounds: obs.image_bounds,
                                grounded_ir: grounded_ir.as_deref(),
                                app_hints: app_hints.as_deref(),
                            };
                            tracked
                                .engine
                                .plan_stream_cancellable(&ctx, tx, Some(cancel_rx))
                                .await
                                .map(|_| ())
                        } else {
                            if let Some(cmd) = local_action {
                                let _ = tx.send(cmd);
                            }
                            drop(tx);
                            Ok(())
                        }
                    };

                    let consume_fut = async {
                        let mut prev_mutated = false;
                        let mut prev_detail = String::new();
                        let mut pending_app_refresh: Option<String> = None;
                        let mut refs_invalidated = false;
                        let mut first_cmd = true;
                        while let Some(cmd) = rx.recv().await {
                            had_any_cmd = true;
                            if first_cmd {
                                cost.infer_us = micros(infer);
                                first_cmd = false;
                            }
                            tokio::task::yield_now().await;
                            if self.is_interrupted() {
                                return Ok(StepDisposition::ReturnOk);
                            }
                            if !run.guidance.is_empty() {
                                return Ok(StepDisposition::BreakTurn);
                            }
                            if (recovery.steered
                                || recovery.respawned
                                || recovery.repaired
                                || recovery.replay_guard)
                                && recovery.seen_mutation(&cmd)
                            {
                                continue;
                            }
                            if let Some(app_name) = pending_app_refresh.take() {
                                if cmd.target_ref().is_some() {
                                    recovery.push_log(
                                        "Refs invalidated after app switch; re-observing".into(),
                                    );
                                    return Ok(StepDisposition::BreakTurn);
                                }
                                let mut refreshed = None;
                                for attempt_idx in 0..INLINE_OPEN_SETTLE_TRIES {
                                    if self.is_interrupted() {
                                        return Ok(StepDisposition::ReturnOk);
                                    }
                                    if let Ok(live) =
                                        self.backend.capture_tree(Some(&app_name), 1500)
                                    {
                                        let norm = normalize_and_hash(live);
                                        let ready = !norm.nodes.is_empty()
                                            || norm.app_pid != tree.app_pid
                                            || norm.app_name.eq_ignore_ascii_case(&app_name);
                                        refreshed = Some(norm);
                                        if ready {
                                            break;
                                        }
                                    }
                                    if attempt_idx + 1 < INLINE_OPEN_SETTLE_TRIES {
                                        tokio::time::sleep(Duration::from_millis(
                                            INLINE_OPEN_SETTLE_STEP_MS,
                                        ))
                                        .await;
                                    }
                                }
                                if let Some(live) = refreshed {
                                    if !live.app_name.is_empty() {
                                        last_app_name = live.app_name.clone();
                                    }
                                    run.last_tree_hash = Some(live.hash.clone());
                                    tree = live;
                                    window_rect = self
                                        .backend
                                        .windows(Some(&app_name))
                                        .or_else(|_| self.backend.windows(None))
                                        .ok()
                                        .and_then(|list| {
                                            let summaries = sf_os::window_summaries(&list);
                                            active_window_rect(&tree, &summaries)
                                        });
                                }
                                base_probe =
                                    self.backend.fast_window_probe(active_target.as_deref());
                                som_marks.clear();
                                prev_mutated = false;
                            }
                            if refs_invalidated && cmd.target_ref().is_some() {
                                recovery.push_log(
                                    "Refs invalidated after state transition; re-observing".into(),
                                );
                                return Ok(StepDisposition::BreakTurn);
                            }
                            if prev_mutated && req.mode != InputMode::DryRun {
                                let live_probe =
                                    self.backend.fast_window_probe(active_target.as_deref());
                                if probe_changed(&base_probe, &live_probe) {
                                    ui_changed = true;
                                    force_vision = true;
                                    recovery.push_log(
                                        "Window or modal state changed mid-stream; re-observing"
                                            .into(),
                                    );
                                    return Ok(StepDisposition::BreakTurn);
                                }
                                if let Some(pt) = coord_point(&cmd)
                                    && let Some(hit) =
                                        self.backend.inspect_point(pt, active_target.as_deref())
                                {
                                    let planned = tree
                                        .nodes
                                        .iter()
                                        .filter(|n| n.bounds.area() > 0 && n.bounds.contains(pt))
                                        .min_by_key(|n| n.bounds.area());
                                    let hit_secure =
                                        hit.get("secure").map(String::as_str) == Some("true");
                                    let hit_name =
                                        hit.get("name").map(String::as_str).unwrap_or("");
                                    let hit_role =
                                        hit.get("role").map(String::as_str).unwrap_or("");
                                    let changed_control = hit_secure
                                        || planned.is_some_and(|n| {
                                            (!n.name.is_empty()
                                                && !hit_name.is_empty()
                                                && hit_name != n.name)
                                                || (!hit_role.is_empty()
                                                    && hit_role != n.role.short_tag()
                                                    && !hit_role.eq_ignore_ascii_case(&format!(
                                                        "{:?}",
                                                        n.role
                                                    )))
                                        });
                                    if changed_control {
                                        ui_changed = true;
                                        force_vision = true;
                                        recovery.push_log(format!(
                                        "Control under ({},{}) changed mid-stream; re-observing",
                                        pt.x, pt.y
                                    ));
                                        return Ok(StepDisposition::BreakTurn);
                                    }
                                }
                                let needs_live_ax =
                                    cmd.target_ref().is_some() || cmd.target_name().is_some();
                                if needs_live_ax {
                                    match self
                                        .backend
                                        .capture_tree(active_target.as_deref(), 1500)
                                        .map(normalize_and_hash)
                                    {
                                        Ok(live) if live.app_pid != tree.app_pid => {
                                            ui_changed = true;
                                            force_vision = true;
                                            run.last_tree_hash = Some(live.hash.clone());
                                            recovery.push_log(format!(
                                                "Focus changed to \"{}\" (pid={})",
                                                live.app_name, live.app_pid
                                            ));
                                            return Ok(StepDisposition::BreakTurn);
                                        }
                                        Ok(live) => {
                                            ui_changed |= live.hash != before_turn_hash;
                                            run.last_tree_hash = Some(live.hash.clone());
                                            let delta_note =
                                                summarize_delta(&diff_trees(&tree, &live), 3);
                                            if !delta_note.is_empty() {
                                                recovery.push_log(format!("AX: {delta_note}"));
                                            }
                                            if let Some(next_ref) = cmd.target_ref()
                                                && let Some(prev) =
                                                    tree.nodes.iter().find(|n| n.ref_id == next_ref)
                                                && live
                                                    .nodes
                                                    .iter()
                                                    .find(|n| n.ref_id == next_ref)
                                                    .is_none_or(|cur| {
                                                        cur.role != prev.role
                                                            || cur.name != prev.name
                                                    })
                                            {
                                                recovery.push_log(format!(
                                                "UI refs shifted after {prev_detail} ({next_ref} changed); re-observing"
                                            ));
                                                return Ok(StepDisposition::BreakTurn);
                                            }
                                            tree = live;
                                        }
                                        Err(err) if allow_desktop_fallback => {
                                            ui_changed = true;
                                            force_vision = true;
                                            recovery.push_log(format!(
                                                "Window refresh changed ({err}); re-observing"
                                            ));
                                            return Ok(StepDisposition::BreakTurn);
                                        }
                                        Err(err) => return Err(err),
                                    }
                                }
                                prev_mutated = false;
                            }

                            let seq = u64::from(run.status.commands_executed) + 1;
                            let user_intent = intent.user_intent(&req.task);
                            let mut verdict =
                                self.gate
                                    .assess_with_intent(&cmd, Some(&tree), &user_intent);
                            if verdict.action != SafetyAction::Deny {
                                self.emit_for(
                                    Some(run.owner.clone()),
                                    SessionEvent::CommandPlanned {
                                        seq,
                                        command: cmd.redacted(),
                                    },
                                );
                            }
                            self.emit_for(
                                Some(run.owner.clone()),
                                SessionEvent::SafetyChecked {
                                    seq,
                                    verdict: verdict.clone(),
                                },
                            );
                            if verdict.action == SafetyAction::Deny {
                                if verdict.rule_id == "target.stale"
                                    && allow_desktop_fallback
                                    && consecutive_failures < MAX_CONSECUTIVE_ACTION_FAILURES
                                {
                                    consecutive_failures = consecutive_failures.saturating_add(1);
                                    let detail = format_step_detail(&cmd);
                                    let msg = format!(
                                        "FAILED: {detail} -> {} (use a current @eN, semantic \"Label\", coordinates, or open_app)",
                                        verdict.reason
                                    );
                                    push_bounded_note(&mut run.notes, &msg);
                                    recovery.push_log(msg);
                                    turn_signatures
                                        .push(format!("stale:{}", command_signature(&cmd)));
                                    force_vision = true;
                                    return Ok(StepDisposition::BreakTurn);
                                }
                                run.status.stop_reason = Some(StopReason::SafetyDenied);
                                bail!("{}", verdict.reason);
                            }

                            if let ActionCommand::AskUser { prompt } = &cmd
                                && req.mode != InputMode::DryRun
                            {
                                return Ok(StepDisposition::AskUser {
                                    seq,
                                    prompt: prompt.clone(),
                                });
                            }

                            let mut resolved_cmd = cmd.clone();
                            let mut pre_click_point: Option<Point> = None;
                            let mut resolve_failure: Option<ExecOutcome> = None;
                            if let Some(target_label) = cmd.target_name() {
                                if target_label.starts_with("@m") {
                                    if let Some(mark) =
                                        som_marks.iter().find(|m| m.mark_id == target_label)
                                    {
                                        if let Some(ax_ref) = &mark.ref_id {
                                            resolved_cmd = bind_target(&cmd, ax_ref);
                                        } else {
                                            let secure_under_mark = req.mode != InputMode::DryRun
                                                && self
                                                    .backend
                                                    .inspect_point(
                                                        mark.center,
                                                        active_target.as_deref(),
                                                    )
                                                    .is_some_and(|hit| {
                                                        hit.get("secure").map(String::as_str)
                                                            == Some("true")
                                                    });
                                            if secure_under_mark {
                                                run.status.stop_reason =
                                                    Some(StopReason::SafetyDenied);
                                                bail!("Secure content is protected");
                                            }
                                            resolved_cmd = match &cmd {
                                                ActionCommand::ClickTarget {
                                                    button,
                                                    count,
                                                    ..
                                                } => ActionCommand::Click {
                                                    x: mark.center.x,
                                                    y: mark.center.y,
                                                    button: *button,
                                                    count: *count,
                                                },
                                                ActionCommand::FocusTarget { .. } => {
                                                    ActionCommand::Click {
                                                        x: mark.center.x,
                                                        y: mark.center.y,
                                                        button: MouseButton::Left,
                                                        count: 1,
                                                    }
                                                }
                                                ActionCommand::TypeTarget { text, .. } => {
                                                    pre_click_point = Some(mark.center);
                                                    ActionCommand::Type { text: text.clone() }
                                                }
                                                ActionCommand::PasteTarget { text, .. } => {
                                                    pre_click_point = Some(mark.center);
                                                    ActionCommand::Paste { text: text.clone() }
                                                }
                                                _ => cmd.clone(),
                                            };
                                        }
                                        if let Some(pt) = pre_click_point {
                                            let focus_click = ActionCommand::Click {
                                                x: pt.x,
                                                y: pt.y,
                                                button: MouseButton::Left,
                                                count: 1,
                                            };
                                            let click_verdict = self.gate.assess_with_intent(
                                                &focus_click,
                                                Some(&tree),
                                                &user_intent,
                                            );
                                            self.escalate_verdict(
                                                run,
                                                seq,
                                                &mut verdict,
                                                click_verdict,
                                            )?;
                                        }
                                        let resolved_verdict = self.gate.assess_with_intent(
                                            &resolved_cmd,
                                            Some(&tree),
                                            &user_intent,
                                        );
                                        self.escalate_verdict(
                                            run,
                                            seq,
                                            &mut verdict,
                                            resolved_verdict,
                                        )?;
                                    } else {
                                        resolve_failure = Some(ExecOutcome {
                                            ok: false,
                                            via: "resolve".into(),
                                            error: Some(format!(
                                                "visual mark {:?} not found in current frame; use a listed @mN, @eN, or label",
                                                target_label
                                            )),
                                            ..Default::default()
                                        });
                                    }
                                } else {
                                    match resolve_ax_target(
                                        target_label,
                                        &tree,
                                        takes_text_target(&cmd),
                                    ) {
                                        TargetResolution::Matched { node, .. } => {
                                            resolved_cmd = bind_target(&cmd, &node.ref_id);
                                            let resolved_verdict = self.gate.assess_with_intent(
                                                &resolved_cmd,
                                                Some(&tree),
                                                &user_intent,
                                            );
                                            self.escalate_verdict(
                                                run,
                                                seq,
                                                &mut verdict,
                                                resolved_verdict,
                                            )?;
                                        }
                                        TargetResolution::Ambiguous { candidates } => {
                                            resolve_failure = Some(ExecOutcome {
                                                ok: false,
                                                via: "resolve".into(),
                                                error: Some(format!(
                                                    "ambiguous target {:?}; candidates: {}",
                                                    target_label,
                                                    format_node_choices(&candidates)
                                                )),
                                                ..Default::default()
                                            });
                                        }
                                        TargetResolution::NotFound { suggestions } => {
                                            let hint = if suggestions.is_empty() {
                                                "no interactive AX targets found; use screenshot or coordinates"
                                            .to_owned()
                                            } else {
                                                format!(
                                                    "closest: {}",
                                                    format_node_choices(&suggestions)
                                                )
                                            };
                                            resolve_failure = Some(ExecOutcome {
                                                ok: false,
                                                via: "resolve".into(),
                                                error: Some(format!(
                                                    "target {:?} not found ({hint})",
                                                    target_label
                                                )),
                                                ..Default::default()
                                            });
                                        }
                                    }
                                }
                            }

                            let mut confirmed_tree: Option<UiTreeSnapshot> = None;
                            if resolve_failure.is_none()
                                && verdict.action == SafetyAction::Confirm
                                && req.mode != InputMode::DryRun
                            {
                                let Some(broker) = broker else {
                                    run.status.state = RunState::Stopped;
                                    run.status.stop_reason = Some(StopReason::ConfirmationDeclined);
                                    run.status.error = Some(
                                    "Approval required but no confirmation channel is available"
                                        .into(),
                                );
                                    return Ok(StepDisposition::ReturnOk);
                                };
                                let confirm_tgt = action_target_rect(&resolved_cmd, &tree);
                                let confirm_cursor =
                                    action_cursor_point(&resolved_cmd, confirm_tgt, window_rect)
                                        .or(last_cursor);
                                last_cursor = confirm_cursor;
                                self.overlay_show(
                                    &tree,
                                    confirm_cursor,
                                    false,
                                    OverlayPhase::Confirming,
                                );
                                if !self
                                    .approve(
                                        &run.owner,
                                        &mut run.status,
                                        &run.progress,
                                        broker,
                                        &resolved_cmd,
                                        &verdict,
                                    )
                                    .await
                                {
                                    run.status.state = RunState::Stopped;
                                    run.status.stop_reason = Some(StopReason::ConfirmationDeclined);
                                    run.status.summary = "Confirmation declined or expired".into();
                                    return Ok(StepDisposition::ReturnOk);
                                }
                                let current = normalize_and_hash(
                                    self.backend.capture_tree(active_target.as_deref(), 1500)?,
                                );
                                let rebound =
                                    match rebind_confirmed_target(&tree, &current, &resolved_cmd) {
                                        Ok(cmd) => cmd,
                                        Err(reason) => {
                                            bail!("Target changed during confirmation ({reason})")
                                        }
                                    };
                                resolved_cmd = rebound;
                                confirmed_tree = Some(current);
                            }

                            if let ActionCommand::Done { summary } = &cmd {
                                let done_check = if req.mode == InputMode::Drive {
                                    LocalDecider::check_done_with_context(
                                        &run.request.task,
                                        summary,
                                        run.status.commands_executed,
                                    )
                                } else {
                                    LocalDecider::check_done(&run.request.task, summary)
                                };
                                if gate.is_none()
                                    && allow_desktop_fallback
                                    && fake_done_rejections < MAX_FAKE_DONE_REJECTIONS
                                    && let DoneCheck::Reject { reason } = done_check
                                {
                                    fake_done_rejections = fake_done_rejections.saturating_add(1);
                                    let msg = format!("REJECTED done: {reason}");
                                    push_bounded_note(&mut run.notes, &msg);
                                    recovery.push_log(msg);
                                    force_vision = true;
                                    return Ok(StepDisposition::BreakTurn);
                                }
                                if let Some(gate) = gate {
                                    let evidence = EvidenceBundle {
                                        before_hash: start_hash.clone(),
                                        after_hash: tree.hash.clone(),
                                        tree_text: obs.text.clone(),
                                        dirty_changed: dirty_seen,
                                        exit_code: None,
                                        receipt_summary: None,
                                        model_summary: summary.clone(),
                                    };
                                    let assessed =
                                        self.judge(gate, &run.request.task, evidence).await;
                                    if !assessed.passed {
                                        let reason =
                                            format!("Completion rejected: {}", assessed.reason);
                                        push_bounded_note(&mut run.notes, &reason);
                                        recovery.push_log(reason.clone());
                                        if !tracker.can_replan() {
                                            run.status.stop_reason = Some(StopReason::ActionFailed);
                                            bail!("{reason}");
                                        }
                                        let state = tracker.fail(reason);
                                        recovery.resume_banner = Some(format_suffix_replan_prompt(
                                            &state,
                                            &run.request.task,
                                        ));
                                        recovery.steered = true;
                                        force_vision = true;
                                        return Ok(StepDisposition::BreakTurn);
                                    }
                                }
                            }

                            let exec_tree = confirmed_tree.as_ref().unwrap_or(&tree);
                            if resolve_failure.is_none()
                                && !matches!(
                                    cmd,
                                    ActionCommand::Done { .. }
                                        | ActionCommand::Fail { .. }
                                        | ActionCommand::Note { .. }
                                )
                            {
                                let tgt = action_target_rect(&resolved_cmd, exec_tree);
                                let cursor = action_cursor_point(&resolved_cmd, tgt, window_rect)
                                    .or(last_cursor);
                                last_cursor = cursor;
                                self.overlay_show(
                                    exec_tree,
                                    cursor,
                                    action_is_click(&resolved_cmd),
                                    OverlayPhase::Acting,
                                );
                            }
                            let dispatch = Instant::now();
                            let mut extra_note = None;
                            if let Some(log) = &audit {
                                log.set_effect_class(verdict.effect_class);
                            }
                            let mut outcome = if let Some(failed) = resolve_failure {
                                failed
                            } else if let ActionCommand::FillSecret {
                                target,
                                slot,
                                origin,
                            } = &resolved_cmd
                            {
                                used_secret_fill = true;
                                if let Some(log) = &audit {
                                    log.intent(
                                        "fill_secret",
                                        Some((turn, attempt, exec_tree.hash.as_str())),
                                    );
                                }
                                let out = if req.mode == InputMode::DryRun {
                                    ExecOutcome::confirmed("dry_run", None, None)
                                } else {
                                    let fill_req = FillRequest {
                                        target: target.clone(),
                                        slot: *slot,
                                        origin: origin.clone(),
                                        actor: Some(run.owner.subject.clone()),
                                        run_id: Some(run.status.run_id.clone()),
                                    };
                                    match self.secret_filler.fill(&fill_req) {
                                        Ok(receipt) => {
                                            ExecOutcome::confirmed(receipt.via, None, None)
                                        }
                                        Err(refusal) => ExecOutcome::not_dispatched(
                                            "secret_refused",
                                            refusal.to_string(),
                                        ),
                                    }
                                };
                                if let Some(log) = &audit {
                                    log.result(&out);
                                }
                                out
                            } else if let ActionCommand::Shell { command } = &resolved_cmd {
                                if let Some(log) = &audit {
                                    log.intent("shell", Some((turn, attempt, tree.hash.as_str())));
                                }
                                let out = if req.mode == InputMode::DryRun {
                                    ExecOutcome::confirmed("dry_run", None, None)
                                } else if let Some(shell) = self.shell.clone() {
                                    let receipt =
                                        run_shell(shell, command.clone()).await.unwrap_or_else(
                                            |e| StepReceipt::failure(-1, e.to_string()),
                                        );
                                    let clipped: String = receipt
                                        .output
                                        .trim()
                                        .chars()
                                        .take(INLINE_SHELL_OUTPUT_LIMIT)
                                        .collect();
                                    if !clipped.is_empty() {
                                        extra_note = Some(clipped.clone());
                                    }
                                    let mut out = if receipt.ok {
                                        ExecOutcome::confirmed("shell", None, None)
                                    } else {
                                        let reason = if clipped.is_empty() {
                                            format!("exit code {}", receipt.exit_code.unwrap_or(-1))
                                        } else {
                                            clipped
                                        };
                                        ExecOutcome::not_dispatched("shell", reason)
                                    };
                                    if let Some(code) = receipt.exit_code {
                                        out.observed.insert("exit_code".into(), code.to_string());
                                    }
                                    out
                                } else {
                                    ExecOutcome::not_dispatched(
                                        "blocked",
                                        "shell executor is not enabled; use open_app or GUI actions",
                                    )
                                };
                                if let Some(log) = &audit {
                                    log.result(&out);
                                }
                                out
                            } else {
                                let _lock = self.dispatch.lock().unwrap();
                                if self.is_interrupted() {
                                    return Ok(StepDisposition::ReturnOk);
                                }
                                let mut pre_click_failed = None;
                                if let Some(pt) = pre_click_point {
                                    let click_cmd = ActionCommand::Click {
                                        x: pt.x,
                                        y: pt.y,
                                        button: MouseButton::Left,
                                        count: 1,
                                    };
                                    let click_out = dispatch_action(
                                        &click_cmd,
                                        Some((turn, attempt, exec_tree)),
                                        active_target.as_deref(),
                                        None,
                                    );
                                    if !click_out.ok {
                                        pre_click_failed = Some(click_out);
                                    }
                                }
                                if let Some(failed) = pre_click_failed {
                                    failed
                                } else {
                                    let send = match resolved_cmd {
                                        ActionCommand::Wait { .. } => {
                                            &ActionCommand::Wait { ms: 0 }
                                        }
                                        _ => &resolved_cmd,
                                    };
                                    dispatch_action(
                                        send,
                                        Some((turn, attempt, exec_tree)),
                                        active_target.as_deref(),
                                        pre_click_point,
                                    )
                                }
                            };

                            if outcome.ok
                                && let ActionCommand::Inspect { rect } = &cmd
                                && let Some(hit) = self
                                    .backend
                                    .inspect_point(rect.center(), active_target.as_deref())
                            {
                                let mut parts = Vec::new();
                                if let Some(role) = hit.get("role") {
                                    parts.push(role.clone());
                                }
                                if let Some(name) = hit.get("name").filter(|s| !s.is_empty()) {
                                    parts.push(format!("{name:?}"));
                                }
                                if let Some(val) = hit.get("value").filter(|s| !s.is_empty()) {
                                    parts.push(format!("={val:?}"));
                                }
                                if !parts.is_empty() {
                                    extra_note = Some(format!("AX at center: {}", parts.join(" ")));
                                }
                                outcome.observed.extend(hit);
                            }

                            let dispatch_us = micros(dispatch);
                            let settle = Instant::now();
                            let mut break_after_cmd = false;
                            let detail = format_step_detail(&cmd);
                            if outcome.ok {
                                consecutive_failures = 0;
                                guard.track(&resolved_cmd);
                                recovery.record(&cmd);
                                executed_trace.push(portable_skill_command(
                                    &cmd,
                                    &resolved_cmd,
                                    &tree,
                                ));
                                push_bounded_step(&mut run.confirmed_steps, format_step(&cmd));
                                tracker.record_verified(format_step(&cmd));
                                let log_entry = match extra_note {
                                    Some(out) => format!("OK: {detail} -> {out}"),
                                    None => format!("OK: {detail}"),
                                };
                                recovery.push_log(log_entry);
                                match &cmd {
                                    ActionCommand::Note { text } => {
                                        push_bounded_note(&mut run.notes, text);
                                        if req.mode != InputMode::DryRun
                                            && let Err(error) = self.memo.add(
                                                MemoKind::Note,
                                                text,
                                                false,
                                                (!tree.app_name.is_empty())
                                                    .then_some(tree.app_name.as_str()),
                                            )
                                        {
                                            self.note_store_error(run, "Memo", error);
                                        }
                                    }
                                    ActionCommand::Say { text } => {
                                        push_bounded_note(&mut run.notes, text);
                                    }
                                    _ => {}
                                }
                                had_inspect |= matches!(
                                    cmd,
                                    ActionCommand::Inspect { .. } | ActionCommand::Screenshot
                                );
                                had_mutating |= cmd.is_mutating();
                                turn_signatures.push(command_signature(&cmd));

                                if let ActionCommand::Wait { ms } = cmd
                                    && req.mode != InputMode::DryRun
                                    && let Some(changed_tree) = self
                                        .adaptive_wait(
                                            u64::from(ms),
                                            allow_desktop_fallback,
                                            active_target.as_deref(),
                                            &base_probe,
                                            &tree.hash,
                                        )
                                        .await
                                {
                                    ui_changed = true;
                                    refs_invalidated = true;
                                    run.last_tree_hash = Some(changed_tree.hash.clone());
                                    if !changed_tree.app_name.is_empty() {
                                        last_app_name = changed_tree.app_name.clone();
                                    }
                                    tree = changed_tree;
                                    som_marks.clear();
                                    base_probe =
                                        self.backend.fast_window_probe(active_target.as_deref());
                                }
                                if let ActionCommand::Say { text } = &cmd {
                                    self.emit_for(
                                        Some(run.owner.clone()),
                                        SessionEvent::Say { text: text.clone() },
                                    );
                                }
                                match &cmd {
                                    ActionCommand::Inspect { rect } => {
                                        force_vision = true;
                                        pending_inspect_crop = Some(*rect);
                                        if req.mode != InputMode::DryRun {
                                            break_after_cmd = true;
                                        }
                                    }
                                    ActionCommand::Screenshot => {
                                        force_vision = true;
                                        if req.mode != InputMode::DryRun {
                                            break_after_cmd = true;
                                        }
                                    }
                                    ActionCommand::OpenApp { app }
                                    | ActionCommand::FocusApp { app }
                                        if req.mode != InputMode::DryRun =>
                                    {
                                        if active_target.is_some() {
                                            active_target = Some(app.clone());
                                        }
                                        ui_changed = true;
                                        force_vision = true;
                                        refs_invalidated = true;
                                        pending_app_refresh = Some(app.clone());
                                    }
                                    ActionCommand::OpenUrl { .. }
                                        if req.mode != InputMode::DryRun =>
                                    {
                                        ui_changed = true;
                                        force_vision = true;
                                        break_after_cmd = true;
                                    }
                                    ActionCommand::Shell { .. }
                                        if req.mode != InputMode::DryRun =>
                                    {
                                        ui_changed = true;
                                        break_after_cmd = true;
                                    }
                                    _ => {}
                                }
                                run.status.commands_executed += 1;
                                run.progress.send_replace(run.status.clone());
                                if !break_after_cmd
                                    && pending_app_refresh.is_none()
                                    && cmd.is_mutating()
                                {
                                    prev_mutated = true;
                                    prev_detail = detail.clone();
                                }
                            }

                            let turn_cost = std::mem::take(&mut cost);
                            let telemetry = ActionTelemetry {
                                seq,
                                command_verb: cmd.verb().into(),
                                via: outcome.via.clone(),
                                observe_us: turn_cost.observe_us,
                                diff_us: turn_cost.diff_us,
                                infer_us: turn_cost.infer_us,
                                safety_us: verdict.elapsed_us,
                                dispatch_us,
                                settle_us: micros(settle),
                                tokens_used: turn_cost.tokens_used,
                                tokens_saved: turn_cost.tokens_saved,
                            };
                            self.emit_for(
                                Some(run.owner.clone()),
                                SessionEvent::CommandExecuted {
                                    seq,
                                    ok: outcome.ok,
                                    via: outcome.via,
                                    error: outcome.error.clone(),
                                    observed: outcome.observed,
                                    telemetry,
                                },
                            );
                            if !outcome.ok {
                                consecutive_failures = consecutive_failures.saturating_add(1);
                                let err_text = outcome.error.as_deref().unwrap_or("Action failed");
                                let fail_msg = format!("FAILED: {detail} -> {err_text}");
                                push_bounded_note(&mut run.notes, &fail_msg);
                                recovery.push_log(fail_msg);
                                force_vision = true;
                                turn_signatures.push(format!("fail:{}", command_signature(&cmd)));
                                if outcome.outcome.is_unknown_after_dispatch() {
                                    run.status.stop_reason = Some(StopReason::ActionFailed);
                                    bail!("unknown_after_dispatch: {err_text}");
                                }
                                if gate.is_some() && tracker.can_replan() {
                                    let reason =
                                        format!("{} failed: {err_text}", format_step(&cmd));
                                    let state = tracker.fail(reason);
                                    recovery.resume_banner = Some(format_suffix_replan_prompt(
                                        &state,
                                        &run.request.task,
                                    ));
                                    recovery.steered = true;
                                    return Ok(StepDisposition::BreakTurn);
                                }
                                if gate.is_none()
                                    && allow_desktop_fallback
                                    && consecutive_failures < MAX_CONSECUTIVE_ACTION_FAILURES
                                {
                                    return Ok(StepDisposition::BreakTurn);
                                }
                                run.status.stop_reason = Some(StopReason::ActionFailed);
                                bail!("{err_text}");
                            }
                            if let ActionCommand::Done { summary } = cmd {
                                if allow_desktop_fallback
                                    && req.mode != InputMode::DryRun
                                    && !handed_off
                                    && !used_secret_fill
                                    && !executed_trace.is_empty()
                                    && let Err(error) = self.skills.record_success_with_entry(
                                        &req.task,
                                        &entry_app_name,
                                        &last_app_name,
                                        &executed_trace,
                                    )
                                {
                                    self.note_store_error(run, "Skill", error);
                                }
                                self.overlay_show(&tree, last_cursor, false, OverlayPhase::Done);
                                run.status.state = RunState::Done;
                                run.status.stop_reason = Some(StopReason::Completed);
                                run.status.resumable = Some(false);
                                run.status.summary = summary;
                                return Ok(StepDisposition::ReturnOk);
                            }
                            if let ActionCommand::Fail { reason } = cmd {
                                run.status.state = RunState::Failed;
                                run.status.stop_reason = Some(StopReason::ActionFailed);
                                run.status.summary = reason.clone();
                                run.status.error = Some(reason);
                                return Ok(StepDisposition::ReturnOk);
                            }
                            if !has_session {
                                self.overlay_show(&tree, last_cursor, false, OverlayPhase::Done);
                                run.status.state = RunState::Done;
                                run.status.stop_reason = Some(StopReason::Completed);
                                run.status.resumable = Some(false);
                                run.status.summary = "Action complete".into();
                                return Ok(StepDisposition::ReturnOk);
                            }
                            if break_after_cmd {
                                return Ok(StepDisposition::BreakTurn);
                            }
                        }
                        Ok(StepDisposition::Continue)
                    };

                    tokio::pin!(plan_fut);
                    tokio::pin!(consume_fut);
                    let mut plan_result: Option<Result<()>> = None;
                    let consume_result = loop {
                        tokio::select! {
                            res = &mut consume_fut => break res,
                            res = &mut plan_fut, if plan_result.is_none() => {
                                plan_result = Some(res);
                            }
                        }
                    };
                    let (plan_res, drain_timed_out) = match &consume_result {
                        Err(_) | Ok(StepDisposition::ReturnOk) => {
                            let _ = cancel_tx.send(true);
                            (Ok(()), false)
                        }
                        Ok(StepDisposition::BreakTurn | StepDisposition::AskUser { .. }) => {
                            let _ = cancel_tx.send(true);
                            match plan_result {
                                Some(res) => (res, false),
                                None => match tokio::time::timeout(
                                    Duration::from_millis(BREAK_TURN_DRAIN_MS),
                                    &mut plan_fut,
                                )
                                .await
                                {
                                    Ok(res) => (res, false),
                                    Err(_) => (Ok(()), true),
                                },
                            }
                        }
                        Ok(StepDisposition::Continue) => match plan_result {
                            Some(res) => (res, false),
                            None => {
                                match tokio::time::timeout(Duration::from_secs(5), &mut plan_fut)
                                    .await
                                {
                                    Ok(res) => (res, false),
                                    Err(_) => (Ok(()), true),
                                }
                            }
                        },
                    };
                    (consume_result, plan_res, drain_timed_out)
                };
                let disposition = consume_result?;
                if matches!(disposition, StepDisposition::ReturnOk) {
                    return Ok(());
                }
                if drain_timed_out && let (Some(tracked), Some(m)) = (session.as_mut(), manifest) {
                    let _ = tracked.engine.interrupt().await;
                    if let Ok(fresh) = EngineSession::new(m, req.model.as_deref()) {
                        tracked.engine = fresh;
                    }
                }
                if let StepDisposition::AskUser { seq, prompt } = disposition {
                    handoff = Some((seq, prompt));
                    break;
                }

                match plan_res {
                    Ok(()) => {
                        recovery.resume_banner = None;
                        recovery.turn_limit_strikes = 0;
                        break;
                    }
                    Err(err) if had_any_cmd => {
                        recovery.push_log(format!("Stream ended early ({err}); re-observing"));
                        force_vision = true;
                        break;
                    }
                    Err(err) => {
                        let Some(tracked) = session.as_mut() else {
                            return Err(err);
                        };
                        let Some(m) = manifest else {
                            return Err(err);
                        };
                        let handle = recovery
                            .handle_plan_error(
                                self,
                                &mut tracked.engine,
                                m,
                                &req,
                                active_target.as_deref(),
                                &mut tree,
                                &mut img_opt,
                                &mut prompt_text,
                                dry_run,
                                &run.notes,
                                err,
                            )
                            .await;
                        if recovery.retry_limit_hit {
                            *retry_limit_hit = true;
                        }
                        handle?;
                        prompt_override = Some(prompt_text);
                        image_override = Some(img_opt);
                        attempt += 1;
                    }
                }
            }

            if let Some((seq, prompt)) = handoff {
                let telemetry = ActionTelemetry {
                    seq,
                    command_verb: "ask_user".into(),
                    via: "user".into(),
                    observe_us: obs.observe_us,
                    diff_us: obs.diff_us,
                    infer_us: 0,
                    safety_us: 0,
                    dispatch_us: 0,
                    settle_us: 0,
                    tokens_used: used,
                    tokens_saved: saved,
                };
                if !self
                    .settle_handoff(run, &prompt, broker.is_some(), telemetry)
                    .await
                {
                    return Ok(());
                }
                if session.is_none() {
                    run.status.state = RunState::Done;
                    run.status.stop_reason = Some(StopReason::Completed);
                    run.status.summary = "Action complete".into();
                    return Ok(());
                }
                let done = format!(
                    "The user finished the step you asked for ({prompt}). The screen has changed: plan from this new observation and continue the task."
                );
                push_bounded_note(&mut run.notes, &done);
                recovery.push_log(done.clone());
                recovery.resume_banner = Some(done);
                recovery.mutation_sigs.clear();
                *perception = Default::default();
                run.last_tree_hash = None;
                pending_inspect_crop = None;
                force_vision = true;
                consecutive_failures = 0;
                handed_off = true;
                executed_trace.clear();
                turn -= 1;
                continue;
            }

            if session.is_some() {
                match run.budget.evaluate_turn_end(
                    turn,
                    req.mode,
                    ui_changed,
                    had_inspect,
                    had_mutating,
                    turn_signatures,
                ) {
                    BudgetDecision::Continue => {}
                    BudgetDecision::Extended {
                        previous_limit,
                        new_limit,
                        reason,
                    } => {
                        run.status.turn_budget = Some(new_limit);
                        run.status.extensions_used = Some(run.budget.extensions_used);
                        run.progress.send_replace(run.status.clone());
                        self.emit_for(
                            Some(run.owner.clone()),
                            SessionEvent::BudgetAdjusted {
                                turn,
                                previous_limit,
                                new_limit,
                                hard_max_turns: run.budget.hard_max_turns,
                                tokens_used: run.budget.context_tokens_used,
                                max_context_tokens: run.budget.max_context_tokens,
                                reason,
                            },
                        );
                        self.status_for(&run.owner, &run.status);
                    }
                    BudgetDecision::Stop(reason) => {
                        run.status.state = RunState::Stopped;
                        run.status.stop_reason = Some(reason);
                        run.status.summary = match reason {
                            StopReason::TurnBudgetExhausted => "Turn limit reached",
                            StopReason::ContextLimitReached => "Context limit reached",
                            StopReason::StagnationLimitReached => {
                                "No progress detected; stopped to avoid loop"
                            }
                            _ => "Stopped",
                        }
                        .into();
                        return Ok(());
                    }
                }
            }
        }
    }

    async fn execute_profile(
        &self,
        run: &mut Run,
        profile: StepProfile,
        broker: Option<&ConfirmBroker>,
        session: &mut Option<TrackedSession>,
        audit: Option<&AuditLog<'_>>,
    ) -> Result<()> {
        let engine = &mut session.as_mut().context("Missing engine session")?.engine;
        let gate = self.completion_gate.clone().unwrap_or_default();
        let mode = run.request.mode;
        let via = match (mode, profile) {
            (InputMode::DryRun, _) => "dry_run",
            (_, StepProfile::Browser) => "browser",
            _ => "shell",
        };
        let mut task = run.request.task.clone();
        let mut intent = run.intent.clone();
        let mut tracker = PartialReplanTracker::new(gate.max_replans);
        let mut banner = run.resume_banner.take();
        let mut evidence = EvidenceBundle::default();
        let mut last_output = String::new();
        let mut turn: u32 = 0;
        loop {
            turn = turn.saturating_add(1);
            if self.is_interrupted() {
                return Ok(());
            }
            if turn > run.budget.allocated_turns {
                run.status.state = RunState::Stopped;
                run.status.stop_reason = Some(StopReason::TurnBudgetExhausted);
                run.status.summary = "Turn limit reached".into();
                return Ok(());
            }
            run.status.turn = turn;
            while let Ok(steering) = run.guidance.try_recv() {
                intent.steer(&task, &steering, false);
                run.intent.clone_from(&intent);
                let note = steering.note;
                push_bounded_note(&mut run.notes, &note);
                task.push_str("\n[Live Steering Instruction]\n");
                task.push_str(&note);
            }
            let mut prompt = profile_tool_prompt(profile).to_owned();
            if let Some(banner) = banner.take() {
                prompt.push('\n');
                prompt.push_str(&banner);
            }
            prompt.push_str("\nTask: ");
            prompt.push_str(&task);
            if !last_output.is_empty() {
                prompt.push_str("\nLast output:\n");
                prompt.extend(last_output.chars().take(PROFILE_OUTPUT_LIMIT));
            }
            let tokens = estimate_text_tokens(&prompt);
            let ctx_exceeded = run.budget.record_context_tokens(tokens);
            run.status.tokens_used = run.status.tokens_used.saturating_add(tokens);
            run.status.context_tokens_used = Some(run.budget.context_tokens_used);
            if ctx_exceeded {
                run.status.state = RunState::Stopped;
                run.status.stop_reason = Some(StopReason::ContextLimitReached);
                run.status.summary = "Context limit reached".into();
                return Ok(());
            }
            let infer = Instant::now();
            let answer = engine.turn(&prompt, None).await?;
            let mut infer_us = micros(infer);
            let steps = parse_profile_steps(profile, &answer);
            ensure!(!steps.is_empty(), "Engine reply had no valid tool lines");
            for step in steps {
                tokio::task::yield_now().await;
                if self.is_interrupted() {
                    return Ok(());
                }
                if !run.guidance.is_empty() {
                    break;
                }
                let label = step.describe();
                let done = matches!(step, ProfileStep::Done { .. });
                if !done && tracker.replans > 0 && tracker.is_verified(&label) {
                    continue;
                }
                let seq = u64::from(run.status.commands_executed) + 1;
                if let ProfileStep::Browser(BrowserAction::Open { url }) = &step
                    && let SurfaceVerdict::Deny { code, reason } =
                        self.surface_policy.check_url(url)
                {
                    run.status.stop_reason = Some(StopReason::SafetyDenied);
                    bail!("surface_denied:{code}: {reason}");
                }
                let probe = step.safety_command();
                let user_intent = intent.user_intent(&task);
                let verdict = self.gate.assess_with_intent(&probe, None, &user_intent);
                self.emit_for(
                    Some(run.owner.clone()),
                    SessionEvent::SafetyChecked {
                        seq,
                        verdict: verdict.clone(),
                    },
                );
                if verdict.action == SafetyAction::Deny {
                    run.status.stop_reason = Some(StopReason::SafetyDenied);
                    bail!("{}", verdict.reason);
                }
                if verdict.action == SafetyAction::Confirm && mode != InputMode::DryRun {
                    let Some(broker) = broker else {
                        run.status.state = RunState::Stopped;
                        run.status.stop_reason = Some(StopReason::ConfirmationDeclined);
                        run.status.error = Some(
                            "Approval required but no confirmation channel is available".into(),
                        );
                        return Ok(());
                    };
                    if !self
                        .approve(
                            &run.owner,
                            &mut run.status,
                            &run.progress,
                            broker,
                            &probe,
                            &verdict,
                        )
                        .await
                    {
                        run.status.state = RunState::Stopped;
                        run.status.stop_reason = Some(StopReason::ConfirmationDeclined);
                        run.status.summary = "Confirmation declined or expired".into();
                        return Ok(());
                    }
                }
                if let ProfileStep::AskUser { prompt } = &step
                    && mode != InputMode::DryRun
                {
                    let telemetry = ActionTelemetry {
                        seq,
                        command_verb: step.verb().into(),
                        via: "user".into(),
                        observe_us: 0,
                        diff_us: 0,
                        infer_us: std::mem::take(&mut infer_us),
                        safety_us: verdict.elapsed_us,
                        dispatch_us: 0,
                        settle_us: 0,
                        tokens_used: tokens,
                        tokens_saved: 0,
                    };
                    if !self
                        .settle_handoff(run, prompt, broker.is_some(), telemetry)
                        .await
                    {
                        return Ok(());
                    }
                    let done = format!(
                        "The user finished the step you asked for ({prompt}). The state has changed: check the current state again before done, then continue the task."
                    );
                    push_bounded_note(&mut run.notes, &done);
                    banner = Some(done);
                    evidence = EvidenceBundle::default();
                    last_output.clear();
                    tracker.verified_prefix.clear();
                    turn -= 1;
                    break;
                }
                let failure = if let ProfileStep::Done { summary } = &step {
                    evidence.model_summary.clone_from(summary);
                    let assessed = self.judge(&gate, &task, evidence.clone()).await;
                    if assessed.passed {
                        run.status.state = RunState::Done;
                        run.status.stop_reason = Some(StopReason::Completed);
                        run.status.resumable = Some(false);
                        run.status.summary.clone_from(summary);
                        return Ok(());
                    }
                    format!("Completion rejected: {}", assessed.reason)
                } else {
                    if let Some(log) = audit {
                        log.set_effect_class(verdict.effect_class);
                        log.intent(step.verb(), Some((turn, 1, evidence.after_hash.as_str())));
                    }
                    let dispatch = Instant::now();
                    let receipt = if mode == InputMode::DryRun {
                        StepReceipt {
                            ok: true,
                            state_hash: evidence.after_hash.clone(),
                            ..Default::default()
                        }
                    } else {
                        self.dispatch_profile(step.clone())
                            .await
                            .unwrap_or_else(|error| StepReceipt::failure(-1, error.to_string()))
                    };
                    let error = (!receipt.ok).then(|| {
                        receipt
                            .output
                            .chars()
                            .take(PROFILE_OUTPUT_LIMIT)
                            .collect::<String>()
                    });
                    let outcome = if receipt.ok {
                        ExecOutcome::confirmed(via, None, None)
                    } else {
                        ExecOutcome::not_dispatched(via, error.clone().unwrap_or_default())
                    };
                    if let Some(log) = audit {
                        log.result(&outcome);
                    }
                    self.emit_for(
                        Some(run.owner.clone()),
                        SessionEvent::CommandExecuted {
                            seq,
                            ok: outcome.ok,
                            via: outcome.via,
                            error: outcome.error,
                            observed: outcome.observed,
                            telemetry: ActionTelemetry {
                                seq,
                                command_verb: step.verb().into(),
                                via: via.into(),
                                observe_us: 0,
                                diff_us: 0,
                                infer_us: std::mem::take(&mut infer_us),
                                safety_us: verdict.elapsed_us,
                                dispatch_us: micros(dispatch),
                                settle_us: 0,
                                tokens_used: tokens,
                                tokens_saved: 0,
                            },
                        },
                    );
                    evidence.exit_code = receipt.exit_code;
                    match error {
                        Some(error) => format!("{label} failed: {error}"),
                        None => {
                            let safe_output = if matches!(
                                step,
                                ProfileStep::Browser(BrowserAction::FillSecret { .. })
                            ) {
                                "secret filled".to_owned()
                            } else {
                                receipt.output
                            };
                            if evidence.before_hash.is_empty() {
                                evidence.before_hash.clone_from(&receipt.state_hash);
                            }
                            evidence.after_hash = receipt.state_hash;
                            evidence.dirty_changed = evidence.before_hash != evidence.after_hash;
                            evidence.tree_text.clone_from(&safe_output);
                            if receipt.receipt.is_some() {
                                evidence.receipt_summary = receipt.receipt;
                            }
                            last_output = safe_output;
                            tracker.record_verified(label.clone());
                            push_bounded_step(&mut run.confirmed_steps, label);
                            run.status.commands_executed += 1;
                            run.progress.send_replace(run.status.clone());
                            continue;
                        }
                    }
                };
                push_bounded_note(&mut run.notes, &failure);
                if !tracker.can_replan() {
                    run.status.stop_reason = Some(StopReason::ActionFailed);
                    bail!("{failure}");
                }
                let state = tracker.fail(failure);
                banner = Some(format_suffix_replan_prompt(&state, &task));
                break;
            }
        }
    }

    async fn settle_handoff(
        &self,
        run: &mut Run,
        prompt: &str,
        answerable: bool,
        mut telemetry: ActionTelemetry,
    ) -> bool {
        let waited = Instant::now();
        let completed = answerable && self.hand_off(run, prompt).await;
        if self.is_interrupted() {
            return false;
        }
        telemetry.dispatch_us = micros(waited);
        self.emit_for(
            Some(run.owner.clone()),
            SessionEvent::CommandExecuted {
                seq: telemetry.seq,
                ok: completed,
                via: "user".into(),
                error: (!completed).then(|| "declined by user".into()),
                observed: Default::default(),
                telemetry,
            },
        );
        if completed {
            run.status.commands_executed += 1;
            run.progress.send_replace(run.status.clone());
            return true;
        }
        push_bounded_note(&mut run.notes, &format!("User declined: {prompt}"));
        run.status.state = RunState::Stopped;
        if answerable {
            run.status.stop_reason = Some(StopReason::UserCancelled);
            run.status.summary = "요청드린 단계를 진행하지 않아 작업을 여기서 멈췄어요.".into();
        } else {
            run.status.stop_reason = Some(StopReason::ConfirmationDeclined);
            run.status.error = Some(format!(
                "직접 해 주셔야 하는 단계가 있는데 이 실행에는 답을 받을 창구가 없어 멈췄어요: {prompt}"
            ));
        }
        false
    }

    fn escalate_verdict(
        &self,
        run: &mut Run,
        seq: u64,
        verdict: &mut SafetyVerdict,
        next: SafetyVerdict,
    ) -> Result<()> {
        let denied = next.action == SafetyAction::Deny;
        if denied
            || (next.action == SafetyAction::Confirm && verdict.action != SafetyAction::Confirm)
        {
            self.emit_for(
                Some(run.owner.clone()),
                SessionEvent::SafetyChecked {
                    seq,
                    verdict: next.clone(),
                },
            );
            if denied {
                run.status.stop_reason = Some(StopReason::SafetyDenied);
                bail!("{}", next.reason);
            }
            *verdict = next;
        }
        Ok(())
    }

    fn note_store_error(&self, run: &mut Run, store: &str, error: anyhow::Error) {
        let note = format!("{store} not saved: {error:#}");
        tracing::warn!("{note}");
        push_bounded_note(&mut run.notes, &note);
        self.emit_for(Some(run.owner.clone()), SessionEvent::Say { text: note });
    }

    async fn hand_off(&self, run: &mut Run, prompt: &str) -> bool {
        let _ = self.backend.release_all();
        self.overlay.hide();
        let request_id = new_id();
        let reply = self.human_inputs.register(PendingHumanInput {
            request_id: request_id.clone(),
            run_id: run.status.run_id.clone(),
            prompt: prompt.to_owned(),
        });
        let _pending = PendingHandoff(&self.human_inputs);
        if self.is_interrupted() {
            return false;
        }
        run.status.state = RunState::NeedsHumanInput;
        run.progress.send_replace(run.status.clone());
        self.status_for(&run.owner, &run.status);
        self.emit_for(
            Some(run.owner.clone()),
            SessionEvent::HumanInputRequired {
                request_id,
                run_id: run.status.run_id.clone(),
                prompt: prompt.to_owned(),
            },
        );
        let completed = tokio::select! {
            biased;
            _ = self.interrupted() => false,
            reply = reply => reply.unwrap_or(false),
        };
        if completed && !self.is_interrupted() {
            run.status.state = RunState::Running;
            run.progress.send_replace(run.status.clone());
            self.status_for(&run.owner, &run.status);
        }
        completed
    }

    async fn approve(
        &self,
        owner: &Principal,
        status: &mut TaskRunStatus,
        progress: &watch::Sender<TaskRunStatus>,
        broker: &ConfirmBroker,
        cmd: &ActionCommand,
        verdict: &SafetyVerdict,
    ) -> bool {
        let id = new_id();
        let timeout_ms = self.config.confirm_timeout_ms;
        let limit = Duration::from_millis(timeout_ms);
        let start = Instant::now();
        let event = SessionEvent::ConfirmationRequired {
            confirmation_id: id.clone(),
            command: cmd.redacted(),
            verdict: verdict.clone(),
            timeout_ms,
        };
        let reply = broker.register_pending(
            &id,
            format_step(cmd),
            verdict.reason.clone(),
            Some((event.clone(), start + limit)),
        );
        if self.is_interrupted() {
            broker.clear();
            return false;
        }
        status.state = RunState::NeedsConfirmation;
        progress.send_replace(status.clone());
        self.status_for(owner, status);
        self.emit_for(Some(owner.clone()), event);
        let allowed = matches!(tokio::time::timeout(limit, reply).await, Ok(Ok(true)))
            && start.elapsed() < limit;
        broker.consume(&id);
        if allowed {
            status.state = RunState::Running;
            progress.send_replace(status.clone());
            self.status_for(owner, status);
        }
        allowed
    }
}
