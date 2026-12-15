use axum::http::{HeaderMap, header, uri::Authority};
use std::{collections::HashMap, net::IpAddr, sync::Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    pub workspace_id: String,
    pub subject: String,
    pub can_read: bool,
    pub can_write: bool,
    pub can_approve: bool,
}

impl Principal {
    pub(crate) fn local(workspace_id: &str) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            subject: "local".into(),
            can_read: true,
            can_write: true,
            can_approve: true,
        }
    }

    pub(crate) fn same_owner(&self, other: &Self) -> bool {
        self.workspace_id == other.workspace_id && self.subject == other.subject
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessMode {
    LocalOnly,
    Authenticated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    Unauthorized,
    Forbidden,
}

pub trait HostAuthorizer: Send + Sync {
    fn authorize(
        &self,
        headers: &HeaderMap,
        host: Option<&str>,
        operation: &str,
    ) -> Result<Principal, AuthError>;
}

pub struct ConstellationAuthPolicy {
    mode: AccessMode,
    workspace_id: String,
    tokens: HashMap<String, Principal>,
}

impl ConstellationAuthPolicy {
    pub fn new(
        mode: AccessMode,
        workspace_id: impl Into<String>,
        tokens: HashMap<String, Principal>,
    ) -> Self {
        Self {
            mode,
            workspace_id: workspace_id.into(),
            tokens,
        }
    }

    pub fn local_only(workspace_id: impl Into<String>) -> Self {
        Self::new(AccessMode::LocalOnly, workspace_id, HashMap::new())
    }

    pub fn authenticated(
        workspace_id: impl Into<String>,
        tokens: HashMap<String, Principal>,
    ) -> Self {
        Self::new(AccessMode::Authenticated, workspace_id, tokens)
    }
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let token = match headers.get(header::AUTHORIZATION) {
        Some(value) => {
            let (scheme, token) = value.to_str().ok()?.split_once(' ')?;
            scheme.eq_ignore_ascii_case("bearer").then_some(token)?
        }
        None => headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .find_map(|pair| pair.trim().strip_prefix("cst_session="))?,
    };
    (1..=16384).contains(&token.len()).then_some(token)
}

fn loopback(host: &str) -> bool {
    !host.contains('@')
        && host.parse::<Authority>().is_ok_and(|authority| {
            let name = authority.host().trim_matches(['[', ']']);
            name.eq_ignore_ascii_case("localhost")
                || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
        })
}

impl HostAuthorizer for ConstellationAuthPolicy {
    fn authorize(
        &self,
        headers: &HeaderMap,
        host: Option<&str>,
        operation: &str,
    ) -> Result<Principal, AuthError> {
        if self.mode == AccessMode::LocalOnly {
            if host.is_some_and(|host| !loopback(host)) {
                return Err(AuthError::Forbidden);
            }
            return Ok(Principal::local(&self.workspace_id));
        }
        let principal = token(headers)
            .and_then(|token| self.tokens.get(token))
            .filter(|p| p.workspace_id == self.workspace_id && !p.subject.trim().is_empty())
            .ok_or(AuthError::Unauthorized)?;
        let allowed = match operation {
            "starfall.read" => principal.can_read,
            "starfall.write" => principal.can_write,
            "decisions.write" => principal.can_approve,
            _ => false,
        };
        allowed
            .then(|| principal.clone())
            .ok_or(AuthError::Forbidden)
    }
}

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
