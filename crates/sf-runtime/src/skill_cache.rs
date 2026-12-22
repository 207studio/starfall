use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sf_protocol::ActionCommand;
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_SKILLS: usize = 64;
const MAX_APPS: usize = 32;
const MAX_TARGETS_PER_APP: usize = 12;
const MAX_REPLAY_STEPS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRecord {
    pub task_key: String,
    #[serde(default)]
    pub entry_app: String,
    pub app_name: String,
    pub steps: Vec<ActionCommand>,
    pub success_count: u32,
    pub last_used_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AppTargetMemory {
    app_key: String,
    app_name: String,
    targets: VecDeque<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct SkillStore {
    skills: VecDeque<SkillRecord>,
    apps: VecDeque<AppTargetMemory>,
}

#[derive(Clone, Default)]
pub struct SkillCache {
    store: Arc<Mutex<SkillStore>>,
    path: Option<PathBuf>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn normalize_task_key(task: &str) -> String {
    task.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_app_key(app: &str) -> String {
    app.trim().to_ascii_lowercase()
}

fn is_portable_step(cmd: &ActionCommand) -> bool {
    match cmd {
        ActionCommand::OpenApp { app } | ActionCommand::FocusApp { app } => !app.trim().is_empty(),
        ActionCommand::OpenUrl { url } => {
            let lower = url.trim().to_ascii_lowercase();
            lower.starts_with("http://") || lower.starts_with("https://")
        }
        ActionCommand::ClickTarget { target, count, .. } => {
            *count > 0 && !target.trim().is_empty() && !target.trim().starts_with('@')
        }
        ActionCommand::FocusTarget { target } => {
            !target.trim().is_empty() && !target.trim().starts_with('@')
        }
        ActionCommand::TypeTarget { target, .. } | ActionCommand::PasteTarget { target, .. } => {
            !target.trim().is_empty() && !target.trim().starts_with('@')
        }
        ActionCommand::Type { .. } | ActionCommand::Paste { .. } => true,
        ActionCommand::Press { keys } => !keys.is_empty(),
        ActionCommand::Wait { ms } => *ms <= 5_000,
        _ => false,
    }
}

fn has_sensitive_hint(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "pin",
        "비밀번호",
        "암호",
    ]
    .iter()
    .any(|w| lower.contains(w))
}

fn command_has_sensitive_hint(cmd: &ActionCommand) -> bool {
    match cmd {
        ActionCommand::FillSecret { .. } => true,
        ActionCommand::Type { text }
        | ActionCommand::TypeRef { text, .. }
        | ActionCommand::TypeTarget { text, .. }
        | ActionCommand::Paste { text }
        | ActionCommand::PasteRef { text, .. }
        | ActionCommand::PasteTarget { text, .. } => has_sensitive_hint(text),
        ActionCommand::ClickTarget { target, .. } | ActionCommand::FocusTarget { target } => {
            has_sensitive_hint(target)
        }
        ActionCommand::OpenUrl { url } => has_sensitive_hint(url),
        _ => false,
    }
}

impl SkillCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_path(path: PathBuf) -> Self {
        let store = Self::load_file(&path).unwrap_or_default();
        Self {
            store: Arc::new(Mutex::new(store)),
            path: Some(path),
        }
    }

    pub fn default_cache_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)?;
        Some(home.join(".cache").join("starfall").join("skills.json"))
    }

    fn load_file(path: &Path) -> Result<SkillStore> {
        let raw = fs::read_to_string(path)?;
        let mut store: SkillStore = serde_json::from_str(&raw)?;
        store.skills.truncate(MAX_SKILLS);
        store.apps.truncate(MAX_APPS);
        for app in &mut store.apps {
            app.targets.truncate(MAX_TARGETS_PER_APP);
        }
        Ok(store)
    }

    fn persist(&self, snapshot: &SkillStore) -> Result<()> {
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

    pub fn lookup_exact(&self, task: &str) -> Option<SkillRecord> {
        let key = normalize_task_key(task);
        if key.is_empty() || has_sensitive_hint(&key) {
            return None;
        }
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        let pos = store.skills.iter().position(|r| r.task_key == key)?;
        let mut rec = store.skills.remove(pos)?;
        if rec.steps.is_empty()
            || rec.steps.len() > MAX_REPLAY_STEPS
            || !rec
                .steps
                .iter()
                .all(|c| is_portable_step(c) && !command_has_sensitive_hint(c))
        {
            return None;
        }
        rec.last_used_ms = now_ms();
        let out = rec.clone();
        store.skills.push_front(rec);
        Some(out)
    }

    pub fn record_success(&self, task: &str, app_name: &str, commands: &[ActionCommand]) {
        self.record_success_with_entry(task, "", app_name, commands);
    }

    pub fn record_success_with_entry(
        &self,
        task: &str,
        entry_app: &str,
        app_name: &str,
        commands: &[ActionCommand],
    ) {
        let app_trimmed = app_name.trim();
        let entry_trimmed = entry_app.trim();
        let app_key = normalize_app_key(app_trimmed);
        let snapshot = {
            let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
            if !app_key.is_empty() {
                let mut labels = Vec::new();
                for cmd in commands {
                    if let Some(label) = cmd.target_name() {
                        let cleaned = label.trim();
                        if !cleaned.is_empty()
                            && !cleaned.starts_with('@')
                            && !has_sensitive_hint(cleaned)
                            && !labels.iter().any(|existing: &String| existing == cleaned)
                        {
                            labels.push(cleaned.to_owned());
                        }
                    }
                }
                if !labels.is_empty() {
                    let mut entry = if let Some(pos) =
                        store.apps.iter().position(|a| a.app_key == app_key)
                    {
                        store.apps.remove(pos).unwrap()
                    } else {
                        AppTargetMemory {
                            app_key: app_key.clone(),
                            app_name: app_trimmed.to_owned(),
                            targets: VecDeque::new(),
                        }
                    };
                    for label in labels {
                        entry.targets.retain(|t| t != &label);
                        entry.targets.push_front(label);
                        entry.targets.truncate(MAX_TARGETS_PER_APP);
                    }
                    store.apps.push_front(entry);
                    store.apps.truncate(MAX_APPS);
                }
            }

            let key = normalize_task_key(task);
            let action_steps: Vec<ActionCommand> = commands
                .iter()
                .filter(|cmd| {
                    !matches!(
                        cmd,
                        ActionCommand::Done { .. }
                            | ActionCommand::Fail { .. }
                            | ActionCommand::Say { .. }
                            | ActionCommand::Note { .. }
                            | ActionCommand::Screenshot
                            | ActionCommand::Inspect { .. }
                    )
                })
                .cloned()
                .collect();
            let cacheable = !key.is_empty()
                && !has_sensitive_hint(&key)
                && !action_steps.is_empty()
                && action_steps.len() <= MAX_REPLAY_STEPS
                && action_steps.iter().any(ActionCommand::is_mutating)
                && action_steps
                    .iter()
                    .all(|cmd| is_portable_step(cmd) && !command_has_sensitive_hint(cmd));
            if cacheable {
                let prev_count = store
                    .skills
                    .iter()
                    .position(|s| s.task_key == key)
                    .and_then(|pos| store.skills.remove(pos))
                    .map_or(0, |old| old.success_count);
                store.skills.push_front(SkillRecord {
                    task_key: key,
                    entry_app: entry_trimmed.to_owned(),
                    app_name: app_trimmed.to_owned(),
                    steps: action_steps,
                    success_count: prev_count.saturating_add(1),
                    last_used_ms: now_ms(),
                });
                store.skills.truncate(MAX_SKILLS);
            }
            self.path.is_some().then(|| store.clone())
        };
        if let Some(snap) = snapshot {
            let _ = self.persist(&snap);
        }
    }

    pub fn invalidate_task(&self, task: &str) {
        let key = normalize_task_key(task);
        if key.is_empty() {
            return;
        }
        let snapshot = {
            let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
            let before = store.skills.len();
            store.skills.retain(|s| s.task_key != key);
            (store.skills.len() != before && self.path.is_some()).then(|| store.clone())
        };
        if let Some(snap) = snapshot {
            let _ = self.persist(&snap);
        }
    }

    pub fn format_app_hints(&self, app_name: &str) -> Option<String> {
        let key = normalize_app_key(app_name);
        if key.is_empty() {
            return None;
        }
        let store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        let entry = store.apps.iter().find(|a| a.app_key == key)?;
        if entry.targets.is_empty() {
            return None;
        }
        let labels = entry
            .targets
            .iter()
            .take(8)
            .map(|t| serde_json::json!(t).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "Known verified targets for {}: {labels}",
            entry.app_name
        ))
    }

    pub fn skill_count(&self) -> usize {
        self.store.lock().unwrap_or_else(|e| e.into_inner()).skills.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_protocol::MouseButton;

    #[test]
    fn records_replays_invalidates_and_formats_app_hints() {
        let cache = SkillCache::new();
        let steps = vec![
            ActionCommand::OpenApp {
                app: "Calculator".into(),
            },
            ActionCommand::ClickTarget {
                target: "6".into(),
                button: MouseButton::Left,
                count: 1,
            },
            ActionCommand::ClickTarget {
                target: "곱하기".into(),
                button: MouseButton::Left,
                count: 1,
            },
            ActionCommand::Done {
                summary: "done".into(),
            },
        ];
        cache.record_success("  Open Calculator   6x7 ", "Calculator", &steps);
        let hit = cache.lookup_exact("Open Calculator 6x7").unwrap();
        assert_eq!(hit.steps.len(), 3);
        assert_eq!(hit.success_count, 1);
        assert!(cache.lookup_exact("open calculator 6x7").is_none());

        let hints = cache.format_app_hints("calculator").unwrap();
        assert!(hints.contains("\"곱하기\"") && hints.contains("\"6\""));

        cache.invalidate_task("Open Calculator 6x7");
        assert!(cache.lookup_exact("Open Calculator 6x7").is_none());
    }

    #[test]
    fn skips_fragile_refs_shell_and_sensitive_tasks() {
        let cache = SkillCache::new();
        cache.record_success(
            "fragile task",
            "Notes",
            &[ActionCommand::ClickRef {
                target_ref: "@e12".into(),
                button: MouseButton::Left,
                count: 1,
            }],
        );
        assert!(cache.lookup_exact("fragile task").is_none());

        cache.record_success(
            "enter password into login",
            "Browser",
            &[ActionCommand::TypeTarget {
                target: "Username".into(),
                text: "alice".into(),
            }],
        );
        assert!(cache.lookup_exact("enter password into login").is_none());

        cache.record_success(
            "run shell echo",
            "Terminal",
            &[ActionCommand::Shell {
                command: "echo hi".into(),
            }],
        );
        assert!(cache.lookup_exact("run shell echo").is_none());
    }

    #[test]
    fn atomic_persistence_roundtrips_cleanly() {
        let dir = std::env::temp_dir().join(format!("sf-skill-test-{}", sf_protocol::new_id()));
        let path = dir.join("skills.json");
        let cache = SkillCache::with_path(path.clone());
        cache.record_success(
            "open calculator",
            "Calculator",
            &[ActionCommand::OpenApp {
                app: "Calculator".into(),
            }],
        );
        let reloaded = SkillCache::with_path(path.clone());
        assert_eq!(reloaded.skill_count(), 1);
        assert!(reloaded.lookup_exact("open calculator").is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
