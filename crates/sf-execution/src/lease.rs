use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex},
};
use tokio::sync::OwnedMutexGuard;

pub const MAIN_COMPUTER_ID: &str = "main";
const LOCAL_COMPUTER_ALIASES: [&str; 3] = [MAIN_COMPUTER_ID, "local", "host"];

pub fn normalize_computer_id(raw: Option<&str>) -> String {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id)
            if !LOCAL_COMPUTER_ALIASES
                .iter()
                .any(|alias| id.eq_ignore_ascii_case(alias)) =>
        {
            id.to_owned()
        }
        _ => MAIN_COMPUTER_ID.to_owned(),
    }
}

pub fn is_main_computer(computer_id: &str) -> bool {
    normalize_computer_id(Some(computer_id)) == MAIN_COMPUTER_ID
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseKind {
    UserDelegate,
    TestHarness,
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseOwner {
    pub kind: LeaseKind,
    pub owner_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

impl LeaseOwner {
    pub fn new(kind: LeaseKind, owner_id: impl Into<String>) -> Self {
        Self {
            kind,
            owner_id: owner_id.into(),
            run_id: None,
        }
    }

    pub fn with_run_id(mut self, run_id: impl Into<String>) -> Self {
        self.run_id = Some(run_id.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseConflict {
    pub computer_id: String,
    pub holder: LeaseOwner,
}

impl fmt::Display for LeaseConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "desktop drive lease on {} is held by {}",
            self.computer_id, self.holder.owner_id
        )
    }
}

impl std::error::Error for LeaseConflict {}

#[derive(Clone, Debug)]
struct ActiveLease {
    owner: LeaseOwner,
    in_flight_starts: usize,
    scoped_guards: usize,
}

#[derive(Clone, Default)]
pub struct DesktopLease {
    inner: Arc<Mutex<HashMap<String, ActiveLease>>>,
}

impl DesktopLease {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_acquire(
        &self,
        computer_id: &str,
        owner: LeaseOwner,
    ) -> Result<DesktopLeaseGuard, LeaseConflict> {
        let key = normalize_computer_id(Some(computer_id));
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match guard.get_mut(&key) {
            Some(active)
                if active.owner.owner_id != owner.owner_id || active.owner.kind != owner.kind =>
            {
                return Err(LeaseConflict {
                    computer_id: key,
                    holder: active.owner.clone(),
                });
            }
            Some(active) => {
                active.scoped_guards = active.scoped_guards.saturating_add(1);
                if owner.run_id.is_some() {
                    active.owner.run_id.clone_from(&owner.run_id);
                }
            }
            None => {
                guard.insert(
                    key.clone(),
                    ActiveLease {
                        owner: owner.clone(),
                        in_flight_starts: 0,
                        scoped_guards: 1,
                    },
                );
            }
        }
        Ok(DesktopLeaseGuard {
            lease: self.clone(),
            computer_id: key,
            owner_id: owner.owner_id,
            kind: owner.kind,
        })
    }

    pub fn try_acquire_start(
        &self,
        computer_id: &str,
        owner_id: impl Into<String>,
        kind: LeaseKind,
    ) -> Result<DesktopLeaseStartGuard, LeaseConflict> {
        let key = normalize_computer_id(Some(computer_id));
        let owner_id = owner_id.into();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match guard.get_mut(&key) {
            Some(active) if active.owner.owner_id != owner_id || active.owner.kind != kind => {
                return Err(LeaseConflict {
                    computer_id: key,
                    holder: active.owner.clone(),
                });
            }
            Some(active) => {
                active.in_flight_starts = active.in_flight_starts.saturating_add(1);
            }
            None => {
                guard.insert(
                    key.clone(),
                    ActiveLease {
                        owner: LeaseOwner::new(kind.clone(), owner_id.clone()),
                        in_flight_starts: 1,
                        scoped_guards: 0,
                    },
                );
            }
        }
        Ok(DesktopLeaseStartGuard {
            lease: self.clone(),
            computer_id: key,
            owner_id,
            kind,
            committed: false,
        })
    }

    pub fn holds(&self, computer_id: &str, owner_id: &str) -> bool {
        let key = normalize_computer_id(Some(computer_id));
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .is_some_and(|active| active.owner.owner_id == owner_id)
    }

    pub fn has_any_for(&self, owner_id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|active| active.owner.owner_id == owner_id)
    }

    pub fn holder(&self, computer_id: &str) -> Option<LeaseOwner> {
        let key = normalize_computer_id(Some(computer_id));
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .map(|active| active.owner.clone())
    }

    pub fn holders(&self) -> HashMap<String, LeaseOwner> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| (k.clone(), v.owner.clone()))
            .collect()
    }

    pub fn reap_idle(&self, is_active: impl Fn(&LeaseOwner) -> bool) -> Vec<String> {
        let candidates: Vec<(String, LeaseOwner)> = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, lease)| lease.in_flight_starts == 0 && lease.scoped_guards == 0)
            .map(|(k, lease)| (k.clone(), lease.owner.clone()))
            .collect();
        let mut released = Vec::new();
        for (computer_id, owner) in candidates {
            if is_active(&owner) {
                continue;
            }
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.get(&computer_id).is_some_and(|lease| {
                lease.owner == owner && lease.in_flight_starts == 0 && lease.scoped_guards == 0
            }) {
                guard.remove(&computer_id);
                released.push(computer_id);
            }
        }
        released
    }

    pub fn release_where(&self, matches: impl Fn(&LeaseOwner) -> bool) -> Vec<String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let released: Vec<String> = guard
            .iter()
            .filter(|(_, lease)| {
                lease.in_flight_starts == 0 && lease.scoped_guards == 0 && matches(&lease.owner)
            })
            .map(|(k, _)| k.clone())
            .collect();
        for key in &released {
            guard.remove(key);
        }
        released
    }

    pub fn release_owner(&self, owner_id: &str) -> Vec<String> {
        self.release_where(|owner| owner.owner_id == owner_id)
    }

    pub fn release_run(&self, owner_id: &str, run_id: &str) -> Vec<String> {
        self.release_where(|owner| {
            owner.owner_id == owner_id && owner.run_id.as_deref() == Some(run_id)
        })
    }

    pub fn clear(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

pub struct DesktopLeaseGuard {
    lease: DesktopLease,
    computer_id: String,
    owner_id: String,
    kind: LeaseKind,
}

impl DesktopLeaseGuard {
    pub fn computer_id(&self) -> &str {
        &self.computer_id
    }
}

impl Drop for DesktopLeaseGuard {
    fn drop(&mut self) {
        let mut guard = self.lease.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = guard.get_mut(&self.computer_id)
            && active.owner.owner_id == self.owner_id
            && active.owner.kind == self.kind
        {
            active.scoped_guards = active.scoped_guards.saturating_sub(1);
            if active.scoped_guards == 0 && active.in_flight_starts == 0 {
                guard.remove(&self.computer_id);
            }
        }
    }
}

pub struct DesktopLeaseStartGuard {
    lease: DesktopLease,
    computer_id: String,
    owner_id: String,
    kind: LeaseKind,
    committed: bool,
}

impl DesktopLeaseStartGuard {
    pub fn commit(&mut self, run_id: String) {
        let mut guard = self.lease.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = guard.get_mut(&self.computer_id)
            && active.owner.owner_id == self.owner_id
            && active.owner.kind == self.kind
        {
            active.owner.run_id = Some(run_id);
            active.in_flight_starts = active.in_flight_starts.saturating_sub(1);
        }
        self.committed = true;
    }
}

impl Drop for DesktopLeaseStartGuard {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut guard = self.lease.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = guard.get_mut(&self.computer_id)
            && active.owner.owner_id == self.owner_id
            && active.owner.kind == self.kind
        {
            active.in_flight_starts = active.in_flight_starts.saturating_sub(1);
            if active.in_flight_starts == 0
                && active.scoped_guards == 0
                && active.owner.run_id.is_none()
            {
                guard.remove(&self.computer_id);
            }
        }
    }
}

type DisplayKey = (String, u32);

#[derive(Default)]
struct DisplayLocks {
    slots: Mutex<HashMap<DisplayKey, Arc<tokio::sync::Mutex<()>>>>,
    holders: Mutex<Vec<DisplayKey>>,
}

#[derive(Clone, Default)]
pub struct DisplayLockTable(Arc<DisplayLocks>);

pub struct DisplayLockGuard {
    key: DisplayKey,
    table: DisplayLockTable,
    _permit: OwnedMutexGuard<()>,
}

impl DisplayLockGuard {
    pub fn key(&self) -> (&str, u32) {
        (&self.key.0, self.key.1)
    }
}

impl Drop for DisplayLockGuard {
    fn drop(&mut self) {
        let mut holders = self.table.0.holders.lock().unwrap();
        if let Some(pos) = holders.iter().position(|held| *held == self.key) {
            holders.remove(pos);
        }
    }
}

impl DisplayLockTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lock_for(&self, computer_id: &str, display_id: u32) -> Arc<tokio::sync::Mutex<()>> {
        self.0
            .slots
            .lock()
            .unwrap()
            .entry((computer_id.to_owned(), display_id))
            .or_default()
            .clone()
    }

    pub async fn acquire_gui(&self, computer_id: &str, display_id: u32) -> DisplayLockGuard {
        let key = (computer_id.to_owned(), display_id);
        let slot = self.lock_for(computer_id, display_id);
        let permit = slot.lock_owned().await;
        self.0.holders.lock().unwrap().push(key.clone());
        DisplayLockGuard {
            key,
            table: self.clone(),
            _permit: permit,
        }
    }

    pub fn active_holders(&self) -> Vec<(String, u32)> {
        let mut holders = self.0.holders.lock().unwrap().clone();
        holders.sort();
        holders
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_lease_rejects_concurrent_drive_between_harness_and_delegate() {
        let lease = DesktopLease::new();
        let harness = lease
            .try_acquire("local", LeaseOwner::new(LeaseKind::TestHarness, "rover-1"))
            .unwrap();
        let conflict = lease
            .try_acquire_start("main", "sf-session-1", LeaseKind::UserDelegate)
            .err()
            .unwrap();
        assert_eq!(conflict.computer_id, "main");
        assert_eq!(conflict.holder.owner_id, "rover-1");
        assert_eq!(conflict.holder.kind, LeaseKind::TestHarness);

        let remote = lease
            .try_acquire_start("mac-mini-2", "sf-session-2", LeaseKind::UserDelegate)
            .unwrap();
        assert!(lease.holds("mac-mini-2", "sf-session-2"));
        drop(remote);
        assert!(lease.holder("mac-mini-2").is_none());

        drop(harness);
        let mut delegate = lease
            .try_acquire_start("main", "sf-session-1", LeaseKind::UserDelegate)
            .unwrap();
        delegate.commit("run-1".into());
        assert!(lease.holds("main", "sf-session-1"));
        assert!(
            lease
                .try_acquire("main", LeaseOwner::new(LeaseKind::TestHarness, "rover-2"))
                .is_err()
        );
        assert_eq!(lease.release_run("sf-session-1", "run-1"), vec!["main"]);
        assert!(lease.holder("main").is_none());
    }
}
