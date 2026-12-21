use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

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

#[derive(Clone, Default)]
pub struct MemoStore {
    inner: Arc<Mutex<MemoDisk>>,
    path: Option<PathBuf>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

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

    pub fn with_path(path: PathBuf) -> Self {
        let disk = Self::load_file(&path).unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(disk)),
            path: Some(path),
        }
    }

    pub fn default_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)?;
        Some(home.join(".cache").join("starfall").join("memo.json"))
    }

    fn load_file(path: &Path) -> Result<MemoDisk> {
        let raw = fs::read_to_string(path)?;
        let mut disk: MemoDisk = serde_json::from_str(&raw)?;
        disk.entries.truncate(MAX_MEMO_ENTRIES);
        Ok(disk)
    }

    fn persist(&self, snapshot: &MemoDisk) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(snapshot)?;
        fs::write(&tmp, bytes).with_context(|| format!("failed to write {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("failed to persist {}", path.display()))?;
        Ok(())
    }

    pub fn add(
        &self,
        kind: MemoKind,
        text: &str,
        pinned: bool,
        source_app: Option<&str>,
    ) -> Option<MemoEntry> {
        let cleaned = clean_text(text);
        if cleaned.is_empty() || contains_sensitive_secret(&cleaned) {
            return None;
        }
        let now = now_ms();
        let (entry, snapshot) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard
                .entries
                .iter_mut()
                .find(|e| e.kind == kind && e.text == cleaned)
            {
                existing.updated_ms = now;
                existing.pinned |= pinned;
                if let Some(app) = source_app.map(str::trim).filter(|s| !s.is_empty()) {
                    existing.source_app = Some(app.to_owned());
                }
                let updated = existing.clone();
                (updated, guard.clone())
            } else {
                guard.next_seq = guard.next_seq.saturating_add(1);
                let id = format!("m-{}-{}", now, guard.next_seq);
                let entry = MemoEntry {
                    id,
                    kind,
                    text: cleaned,
                    pinned,
                    source_app: source_app
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    created_ms: now,
                    updated_ms: now,
                };
                guard.entries.push_front(entry.clone());
                while guard.entries.len() > MAX_MEMO_ENTRIES {
                    if let Some(pos) = guard.entries.iter().rposition(|e| !e.pinned) {
                        guard.entries.remove(pos);
                    } else {
                        guard.entries.pop_back();
                    }
                }
                (entry, guard.clone())
            }
        };
        let _ = self.persist(&snapshot);
        Some(entry)
    }

    pub fn toggle_pin(&self, id: &str) -> Option<bool> {
        let (pinned, snapshot) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let entry = guard.entries.iter_mut().find(|e| e.id == id)?;
            entry.pinned = !entry.pinned;
            entry.updated_ms = now_ms();
            (entry.pinned, guard.clone())
        };
        let _ = self.persist(&snapshot);
        Some(pinned)
    }

    pub fn edit(&self, id: &str, new_text: &str) -> bool {
        let cleaned = clean_text(new_text);
        if cleaned.is_empty() || contains_sensitive_secret(&cleaned) {
            return false;
        }
        let snapshot = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.entries.iter_mut().find(|e| e.id == id) else {
                return false;
            };
            entry.text = cleaned;
            entry.updated_ms = now_ms();
            guard.clone()
        };
        let _ = self.persist(&snapshot);
        true
    }

    pub fn delete(&self, id: &str) -> bool {
        let snapshot = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let before = guard.entries.len();
            guard.entries.retain(|e| e.id != id);
            if guard.entries.len() == before {
                return false;
            }
            guard.clone()
        };
        let _ = self.persist(&snapshot);
        true
    }

    pub fn clear_unpinned(&self) {
        let snapshot = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.entries.retain(|e| e.pinned);
            guard.clone()
        };
        let _ = self.persist(&snapshot);
    }

    pub fn clear_all(&self) {
        let snapshot = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.entries.clear();
            guard.clone()
        };
        let _ = self.persist(&snapshot);
    }

    pub fn list(&self) -> Vec<MemoEntry> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<MemoEntry> = guard.entries.iter().cloned().collect();
        out.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_ms.cmp(&a.updated_ms))
        });
        out
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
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

    #[test]
    fn add_pin_edit_delete_and_persist_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "sf-memo-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let path = dir.join("memo.json");
        let store = MemoStore::with_path(path.clone());

        let m1 = store
            .add(MemoKind::Finding, "Auth token expires in 60s", true, Some("Antigravity"))
            .unwrap();
        let m2 = store
            .add(MemoKind::Note, "Use hstn for cargo builds", false, None)
            .unwrap();
        assert!(store.add(MemoKind::Note, "Bearer secret-token-123", false, None).is_none());

        assert_eq!(store.len(), 2);
        let prompt = store.format_prompt_context().unwrap();
        assert!(prompt.contains("[PIN] [finding] (Antigravity) Auth token expires in 60s"));
        assert!(prompt.contains("[note] Use hstn for cargo builds"));

        assert!(store.edit(&m2.id, "Always run hstn cargo test"));
        assert_eq!(store.toggle_pin(&m2.id), Some(true));

        let reloaded = MemoStore::with_path(path.clone());
        assert_eq!(reloaded.len(), 2);
        assert!(
            reloaded
                .list()
                .iter()
                .any(|e| e.id == m2.id && e.pinned && e.text == "Always run hstn cargo test")
        );

        assert!(reloaded.delete(&m1.id));
        assert_eq!(reloaded.len(), 1);
        reloaded.clear_unpinned();
        assert_eq!(reloaded.len(), 1);
        reloaded.clear_all();
        assert!(reloaded.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn eviction_preserves_pinned_entries_under_capacity_pressure() {
        let store = MemoStore::new();
        let pinned = store
            .add(MemoKind::Finding, "Critical invariant", true, None)
            .unwrap();
        for i in 0..(MAX_MEMO_ENTRIES + 12) {
            store.add(MemoKind::Note, &format!("ephemeral note {i}"), false, None);
        }
        assert_eq!(store.len(), MAX_MEMO_ENTRIES);
        assert!(store.list().iter().any(|e| e.id == pinned.id && e.pinned));
    }
}
