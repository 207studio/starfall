pub mod bench;
pub mod brain;
pub mod constellation;
pub mod mcp;
pub mod server;

pub use bench::{BenchmarkReport, run_benchmarks};
pub use brain::{BrainConfig, ConfirmBroker, StarfallBrain};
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
