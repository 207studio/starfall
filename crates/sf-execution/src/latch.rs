use anyhow::Result;
use std::{collections::HashMap, sync::Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LatchAdmit {
    Allow,
    Paused { latch_id: String },
    Ended { ended_at_ms: i64 },
    Cleared,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LatchRecord {
    pub actor_id: String,
    pub latch_id: String,
    pub paused: bool,
    pub ended_at_ms: Option<i64>,
}

pub trait LatchStore: Send + Sync {
    fn admit(&self, actor_id: &str, human_message_at_ms: Option<i64>) -> Result<LatchAdmit>;
    fn pause(&self, actor_id: &str, latch_id: &str, now_ms: i64) -> Result<bool>;
    fn end(&self, actor_id: &str, now_ms: i64) -> Result<bool>;
    fn end_all(&self, now_ms: i64) -> Result<usize>;
    fn clear(&self, actor_id: &str) -> Result<bool>;

    fn active_pause(&self) -> Result<Option<LatchRecord>> {
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopLatchStore;

impl LatchStore for NoopLatchStore {
    fn admit(&self, _actor_id: &str, _human_message_at_ms: Option<i64>) -> Result<LatchAdmit> {
        Ok(LatchAdmit::Allow)
    }

    fn pause(&self, _actor_id: &str, _latch_id: &str, _now_ms: i64) -> Result<bool> {
        Ok(false)
    }

    fn end(&self, _actor_id: &str, _now_ms: i64) -> Result<bool> {
        Ok(false)
    }

    fn end_all(&self, _now_ms: i64) -> Result<usize> {
        Ok(0)
    }

    fn clear(&self, _actor_id: &str) -> Result<bool> {
        Ok(false)
    }
}

#[derive(Default)]
pub struct MemoryLatchStore {
    rows: Mutex<HashMap<String, LatchRecord>>,
}

impl MemoryLatchStore {
    pub fn new() -> Self {
        Self::default()
    }
}

fn valid_latch_id(latch_id: &str) -> bool {
    !latch_id.is_empty()
        && latch_id.len() <= 64
        && latch_id.bytes().all(|b| b.is_ascii_alphanumeric())
}

impl LatchStore for MemoryLatchStore {
    fn admit(&self, actor_id: &str, human_message_at_ms: Option<i64>) -> Result<LatchAdmit> {
        let mut guard = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = guard.get(actor_id).cloned() else {
            return Ok(LatchAdmit::Allow);
        };
        if entry.paused {
            return Ok(LatchAdmit::Paused {
                latch_id: entry.latch_id,
            });
        }
        let ended_at_ms = entry.ended_at_ms.unwrap_or(i64::MAX);
        if human_message_at_ms.is_some_and(|t| t > ended_at_ms) {
            guard.remove(actor_id);
            return Ok(LatchAdmit::Cleared);
        }
        Ok(LatchAdmit::Ended { ended_at_ms })
    }

    fn pause(&self, actor_id: &str, latch_id: &str, _now_ms: i64) -> Result<bool> {
        if !valid_latch_id(latch_id) {
            return Ok(false);
        }
        let mut guard = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        for (other, rec) in guard.iter_mut() {
            if other != actor_id && rec.latch_id == latch_id {
                rec.latch_id.clear();
            }
        }
        guard.insert(
            actor_id.to_owned(),
            LatchRecord {
                actor_id: actor_id.to_owned(),
                latch_id: latch_id.to_owned(),
                paused: true,
                ended_at_ms: None,
            },
        );
        Ok(true)
    }

    fn end(&self, actor_id: &str, now_ms: i64) -> Result<bool> {
        let mut guard = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rec) = guard.get_mut(actor_id) else {
            return Ok(false);
        };
        if !rec.paused {
            return Ok(false);
        }
        rec.paused = false;
        rec.ended_at_ms = Some(now_ms);
        Ok(true)
    }

    fn end_all(&self, now_ms: i64) -> Result<usize> {
        let mut guard = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        let mut count = 0;
        for rec in guard.values_mut() {
            if rec.paused {
                rec.paused = false;
                rec.ended_at_ms = Some(now_ms);
                count += 1;
            }
        }
        Ok(count)
    }

    fn clear(&self, actor_id: &str) -> Result<bool> {
        Ok(self
            .rows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(actor_id)
            .is_some())
    }

    fn active_pause(&self) -> Result<Option<LatchRecord>> {
        Ok(self
            .rows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .find(|r| r.paused)
            .cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_latch_holds_pause_until_clear_and_ended_until_newer_human_message() {
        let store = MemoryLatchStore::new();
        assert_eq!(store.admit("bot-1", None).unwrap(), LatchAdmit::Allow);
        assert!(store.pause("bot-1", "abc123", 10).unwrap());
        assert_eq!(
            store.admit("bot-1", Some(i64::MAX)).unwrap(),
            LatchAdmit::Paused {
                latch_id: "abc123".into()
            }
        );
        assert!(store.end("bot-1", 20).unwrap());
        assert_eq!(
            store.admit("bot-1", Some(20)).unwrap(),
            LatchAdmit::Ended { ended_at_ms: 20 }
        );
        assert_eq!(store.admit("bot-1", Some(21)).unwrap(), LatchAdmit::Cleared);
        assert_eq!(store.admit("bot-1", None).unwrap(), LatchAdmit::Allow);
    }
}
