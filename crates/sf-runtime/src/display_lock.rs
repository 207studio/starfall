use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::OwnedMutexGuard;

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
