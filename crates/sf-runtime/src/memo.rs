use crate::{
    now_ms,
    store::{JsonStore, Persisted},
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf};

const MAX_MEMO_ENTRIES: usize = 64;
const MAX_PROMPT_MEMOS: usize = 8;
const MAX_ENTRY_CHARS: usize = 360;
const MAX_PROMPT_TOTAL_CHARS: usize = 1_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemoKind {
    #[default]
    Note,
    Finding,
    Steer,
    Annotation,
}

impl MemoKind {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Finding => "finding",
            Self::Steer => "steer",
            Self::Annotation => "annotation",
        }
    }

    pub const fn label_ko(self) -> &'static str {
        match self {
            Self::Note => "메모",
            Self::Finding => "발견",
            Self::Steer => "스티어",
            Self::Annotation => "주석",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoEntry {
    pub id: String,
    pub kind: MemoKind,
    pub text: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app: Option<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct MemoDisk {
    entries: VecDeque<MemoEntry>,
    #[serde(default)]
    next_seq: u64,
}

impl Persisted for MemoDisk {
    fn bound(&mut self) {
        self.entries.truncate(MAX_MEMO_ENTRIES);
    }
}

#[derive(Clone, Default)]
pub struct MemoStore(JsonStore<MemoDisk>);

fn clean_text(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_ENTRY_CHARS)
        .collect()
}

fn contains_sensitive_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "sk-ant-",
        "sk-proj-",
        "ghp_",
        "github_pat_",
        "bearer ",
        "password=",
        "passwd=",
        "api_key=",
        "secret_key=",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

impl MemoStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_path(path: PathBuf) -> Result<Self> {
        Ok(Self(JsonStore::open(path)?))
    }

    pub fn default_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)?;
        Some(home.join(".cache").join("starfall").join("memo.json"))
    }

    pub fn add(
        &self,
        kind: MemoKind,
        text: &str,
        pinned: bool,
        source_app: Option<&str>,
    ) -> Result<Option<MemoEntry>> {
        let cleaned = clean_text(text);
        if cleaned.is_empty() || contains_sensitive_secret(&cleaned) {
            return Ok(None);
        }
        let source_app = source_app
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let now = now_ms();
        let entry = self.0.update(|disk| {
            if let Some(existing) = disk
                .entries
                .iter_mut()
                .find(|e| e.kind == kind && e.text == cleaned)
            {
                existing.updated_ms = now;
                existing.pinned |= pinned;
                if source_app.is_some() {
                    existing.source_app = source_app;
                }
                return existing.clone();
            }
            disk.next_seq = disk.next_seq.saturating_add(1);
            let entry = MemoEntry {
                id: format!("m-{}-{}", now, disk.next_seq),
                kind,
                text: cleaned,
                pinned,
                source_app,
                created_ms: now,
                updated_ms: now,
            };
            disk.entries.push_front(entry.clone());
            while disk.entries.len() > MAX_MEMO_ENTRIES {
                if let Some(pos) = disk.entries.iter().rposition(|e| !e.pinned) {
                    disk.entries.remove(pos);
                } else {
                    disk.entries.pop_back();
                }
            }
            entry
        })?;
        Ok(Some(entry))
    }

    pub fn toggle_pin(&self, id: &str) -> Result<Option<bool>> {
        self.0.update(|disk| {
            let entry = disk.entries.iter_mut().find(|e| e.id == id)?;
            entry.pinned = !entry.pinned;
            entry.updated_ms = now_ms();
            Some(entry.pinned)
        })
    }

    pub fn edit(&self, id: &str, new_text: &str) -> Result<bool> {
        let cleaned = clean_text(new_text);
        if cleaned.is_empty() || contains_sensitive_secret(&cleaned) {
            return Ok(false);
        }
        self.0.update(|disk| {
            let Some(entry) = disk.entries.iter_mut().find(|e| e.id == id) else {
                return false;
            };
            entry.text = cleaned;
            entry.updated_ms = now_ms();
            true
        })
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        self.0.update(|disk| {
            let before = disk.entries.len();
            disk.entries.retain(|e| e.id != id);
            disk.entries.len() != before
        })
    }

    pub fn clear_unpinned(&self) -> Result<()> {
        self.0.update(|disk| disk.entries.retain(|e| e.pinned))
    }

    pub fn clear_all(&self) -> Result<()> {
        self.0.update(|disk| disk.entries.clear())
    }

    pub fn list(&self) -> Vec<MemoEntry> {
        let guard = self.0.read();
        let mut out: Vec<MemoEntry> = guard.entries.iter().cloned().collect();
        out.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_ms.cmp(&a.updated_ms))
        });
        out
    }

    pub fn len(&self) -> usize {
        self.0.read().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn format_prompt_context(&self) -> Option<String> {
        let entries = self.list();
        if entries.is_empty() {
            return None;
        }
        let mut out = String::new();
        for entry in entries.into_iter().take(MAX_PROMPT_MEMOS) {
            let pin_prefix = if entry.pinned { "[PIN] " } else { "" };
            let app_suffix = entry
                .source_app
                .as_deref()
                .map(|app| format!(" ({app})"))
                .unwrap_or_default();
            let line = format!(
                "- {pin_prefix}[{}]{app_suffix} {}\n",
                entry.kind.tag(),
                entry.text
            );
            if out.len() + line.len() > MAX_PROMPT_TOTAL_CHARS {
                break;
            }
            out.push_str(&line);
        }
        (!out.is_empty()).then_some(out.trim_end().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn add_pin_edit_delete_and_persist_round_trip() {
        let dir =
            std::env::temp_dir().join(format!("sf-memo-test-{}-{}", std::process::id(), now_ms()));
        let path = dir.join("memo.json");
        let store = MemoStore::with_path(path.clone()).unwrap();

        let m1 = store
            .add(
                MemoKind::Finding,
                "Auth token expires in 60s",
                true,
                Some("Antigravity"),
            )
            .unwrap()
            .unwrap();
        let m2 = store
            .add(MemoKind::Note, "Use hstn for cargo builds", false, None)
            .unwrap()
            .unwrap();
        assert!(
            store
                .add(MemoKind::Note, "Bearer secret-token-123", false, None)
                .unwrap()
                .is_none()
        );

        assert_eq!(store.len(), 2);
        let prompt = store.format_prompt_context().unwrap();
        assert!(prompt.contains("[PIN] [finding] (Antigravity) Auth token expires in 60s"));
        assert!(prompt.contains("[note] Use hstn for cargo builds"));

        assert!(store.edit(&m2.id, "Always run hstn cargo test").unwrap());
        assert_eq!(store.toggle_pin(&m2.id).unwrap(), Some(true));

        let reloaded = MemoStore::with_path(path.clone()).unwrap();
        assert_eq!(reloaded.len(), 2);
        assert!(
            reloaded
                .list()
                .iter()
                .any(|e| e.id == m2.id && e.pinned && e.text == "Always run hstn cargo test")
        );

        assert!(reloaded.delete(&m1.id).unwrap());
        assert_eq!(reloaded.len(), 1);
        reloaded.clear_unpinned().unwrap();
        assert_eq!(reloaded.len(), 1);
        reloaded.clear_all().unwrap();
        assert!(reloaded.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn eviction_preserves_pinned_entries_under_capacity_pressure() {
        let store = MemoStore::new();
        let pinned = store
            .add(MemoKind::Finding, "Critical invariant", true, None)
            .unwrap()
            .unwrap();
        for i in 0..(MAX_MEMO_ENTRIES + 12) {
            store
                .add(MemoKind::Note, &format!("ephemeral note {i}"), false, None)
                .unwrap();
        }
        assert_eq!(store.len(), MAX_MEMO_ENTRIES);
        assert!(store.list().iter().any(|e| e.id == pinned.id && e.pinned));
    }
}
