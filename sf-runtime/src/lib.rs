pub mod adaptive;
pub mod bench;
pub mod brain;
pub mod constellation;
pub mod mcp;
pub mod server;

pub use adaptive::{
    ABSOLUTE_MAX_CONTEXT_TOKENS, ABSOLUTE_MAX_TURNS, AdaptiveBudget, BudgetDecision,
    DEFAULT_EXTENSION_STEP, DEFAULT_HARD_MAX_TURNS, DEFAULT_MAX_CONTEXT_TOKENS,
    DEFAULT_STAGNATION_LIMIT, DEFAULT_TRANSIENT_RETRIES, TaskComplexity, classify_task_complexity,
};
pub use bench::{BenchmarkReport, run_benchmarks};
pub use brain::{BrainConfig, ConfirmBroker, PendingConfirmation, StarfallBrain};
pub use constellation::{
    AccessMode, AuditPhase, AuditReceipt, AuthError, ConstellationAuthPolicy, HostAuthorizer,
    MemoryReceiptSink, Principal, ReceiptSink,
};
pub use server::{
    RuntimeState, build_app_router, mounted_router, mounted_routes, serve, starfall_router,
    starfall_routes,
};

#[cfg(test)]
mod tests;
