use sf_protocol::{DispatchOutcome, EffectClass};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditPhase {
    Intent,
    Result,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AuditReceipt {
    pub run_id: String,
    pub turn_id: String,
    pub attempt_id: String,
    pub seq: u64,
    pub workspace_id: String,
    pub subject: String,
    pub command_verb: String,
    pub target_hash: String,
    pub phase: AuditPhase,
    pub ok: bool,
    pub via: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_class: Option<EffectClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch_outcome: Option<DispatchOutcome>,
    pub timestamp_ms: i64,
}

pub trait ReceiptSink: Send + Sync {
    fn record(&self, receipt: AuditReceipt);
}

#[derive(Default)]
pub struct MemoryReceiptSink(Mutex<Vec<AuditReceipt>>);

impl MemoryReceiptSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn receipts(&self) -> Vec<AuditReceipt> {
        self.0.lock().unwrap().clone()
    }
}

impl ReceiptSink for MemoryReceiptSink {
    fn record(&self, receipt: AuditReceipt) {
        self.0.lock().unwrap().push(receipt);
    }
}
