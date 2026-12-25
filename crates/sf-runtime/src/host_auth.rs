use axum::http::{HeaderMap, header, uri::Authority};
use std::{collections::HashMap, net::IpAddr};

pub use sf_execution::{AuditPhase, AuditReceipt, MemoryReceiptSink, ReceiptSink};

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

    pub fn same_owner(&self, other: &Self) -> bool {
        self.workspace_id == other.workspace_id && self.subject == other.subject
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessMode {
    LocalOnly,
    Authenticated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Read,
    Write,
    Decide,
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
        operation: Operation,
    ) -> Result<Principal, AuthError>;
}

pub struct HostAuthPolicy {
    mode: AccessMode,
    workspace_id: String,
    tokens: HashMap<String, Principal>,
    session_cookie: String,
}

impl HostAuthPolicy {
    pub fn new(
        mode: AccessMode,
        workspace_id: impl Into<String>,
        tokens: HashMap<String, Principal>,
    ) -> Self {
        Self {
            mode,
            workspace_id: workspace_id.into(),
            tokens,
            session_cookie: "sf_session".into(),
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

    pub fn with_session_cookie(mut self, cookie_name: impl Into<String>) -> Self {
        self.session_cookie = cookie_name.into();
        self
    }
}

fn token<'a>(headers: &'a HeaderMap, cookie_name: &str) -> Option<&'a str> {
    let prefix = format!("{cookie_name}=");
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
            .find_map(|pair| pair.trim().strip_prefix(&prefix))?,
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

impl HostAuthorizer for HostAuthPolicy {
    fn authorize(
        &self,
        headers: &HeaderMap,
        host: Option<&str>,
        operation: Operation,
    ) -> Result<Principal, AuthError> {
        if self.mode == AccessMode::LocalOnly {
            if !host.is_some_and(loopback) {
                return Err(AuthError::Forbidden);
            }
            return Ok(Principal::local(&self.workspace_id));
        }
        let principal = token(headers, &self.session_cookie)
            .and_then(|token| self.tokens.get(token))
            .filter(|p| p.workspace_id == self.workspace_id && !p.subject.trim().is_empty())
            .ok_or(AuthError::Unauthorized)?;
        let allowed = match operation {
            Operation::Read => principal.can_read,
            Operation::Write => principal.can_write,
            Operation::Decide => principal.can_approve,
        };
        allowed
            .then(|| principal.clone())
            .ok_or(AuthError::Forbidden)
    }
}
