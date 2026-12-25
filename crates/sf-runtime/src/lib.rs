pub mod adaptive;
pub mod assessor;
pub mod bench;
pub mod brain;
pub mod decider;
pub mod dispatch_shield;
pub mod host_auth;
pub mod human_input;
pub mod intent;
pub mod mcp;
pub mod memo;
pub mod profile;
pub mod readiness;
pub mod server;
pub mod skill_cache;
mod store;

pub use adaptive::{
    ABSOLUTE_MAX_CONTEXT_TOKENS, ABSOLUTE_MAX_TURNS, AdaptiveBudget, BudgetDecision,
    DEFAULT_EXTENSION_STEP, DEFAULT_HARD_MAX_TURNS, DEFAULT_MAX_CONTEXT_TOKENS,
    DEFAULT_STAGNATION_LIMIT, DEFAULT_TRANSIENT_RETRIES, TaskComplexity, classify_task_complexity,
};
pub use assessor::{
    CompletionGate, DEFAULT_MAX_REPLANS, EvidenceBundle, ModelAssessor, PartialReplanTracker,
    PostCondition, SessionModelAssessor, assess_deterministic, assessor_prompt,
    format_suffix_replan_prompt, parse_assessor_reply,
};
pub use bench::{BenchmarkReport, run_benchmarks};
pub use brain::{BrainConfig, ConfirmBroker, PendingConfirmation, StarfallBrain};
pub use decider::{DoneCheck, LocalDecider};
pub use dispatch_shield::{DispatchShield, RaisedShield};
pub use host_auth::{
    AccessMode, AuditPhase, AuditReceipt, AuthError, HostAuthPolicy, HostAuthorizer,
    MemoryReceiptSink, Operation, Principal, ReceiptSink,
};
pub use human_input::{HumanInputBroker, PendingHumanInput};
pub use intent::RunIntent;
pub use memo::{MemoEntry, MemoKind, MemoStore};
pub use profile::{
    BrowserAction, BrowserExecutor, LocalShellExecutor, MockBrowserExecutor, MockShellExecutor,
    ProfileStep, ShellExecutor, StepReceipt, classify_step_profile, fingerprint,
    parse_profile_steps, profile_tool_prompt, requires_display_lock,
};
pub use server::{
    RuntimeState, build_app_router, mounted_router, mounted_routes, serve, starfall_router,
    starfall_routes,
};
pub use sf_execution::{
    AllowAllSurfacePolicy, DenyAllSecretFiller, DesktopLease, DesktopLeaseGuard,
    DesktopLeaseStartGuard, DisplayLockGuard, DisplayLockTable, FrameAudience, FrameSource,
    LatchAdmit, LatchRecord, LatchStore, LeaseConflict, LeaseKind, LeaseOwner, MemoryLatchStore,
    ScopedOsBackend, SecretFiller, SurfacePolicy, SurfaceVerdict, mask_rects, mask_secure_fields,
};
pub use sf_overlay::{OverlayCommand, OverlayHandle, OverlayPhase};
pub use skill_cache::{SkillCache, SkillRecord, normalize_task_key};

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(test)]
mod tests;
