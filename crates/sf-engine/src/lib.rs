pub mod driver;
pub mod ledger;
pub mod parser;
pub mod roles;
pub mod session;

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub use driver::{
    EngineManifest, EngineProbe, EngineRegistry, EngineSelection, WireDialect, select_engine,
};
pub use ledger::{TokenLedger, estimate_text_tokens};
pub use parser::{LineCommandParser, parse_line};
pub use roles::RoleResolver;
pub use session::{
    BuiltinDemo, EngineError, EngineErrorKind, EngineImage, EngineSession, PlanContext,
};
pub use sf_protocol::{RoleBinding, RolePlan, RoleTier, StarfallRole};
