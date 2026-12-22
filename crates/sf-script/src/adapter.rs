use crate::{Node, Provider, State};
use sf_execution::{DenyAllSecretFiller, SecretFiller};
use sf_os::OsBackend;
use sf_protocol::{
    ActionCommand, FillRequest, InputMode, MouseButton, SecretSlot, UiNode, UiRole, UiTreeSnapshot,
};
use std::sync::Arc;

pub fn ui_role_to_script_role(role: UiRole) -> &'static str {
    match role {
        UiRole::Window => "window",
        UiRole::Button => "button",
        UiRole::TextField | UiRole::TextArea | UiRole::SearchField => "field",
        UiRole::Link => "link",
        UiRole::MenuItem => "menu",
        UiRole::Tab => "tab",
        UiRole::CheckBox => "check",
        UiRole::RadioButton => "radio",
        UiRole::ComboBox => "popup",
        UiRole::List => "list",
        UiRole::ListItem => "item",
        UiRole::StaticText => "text",
        UiRole::Image => "image",
        UiRole::Group | UiRole::Unknown => "group",
        UiRole::ScrollArea => "region",
        UiRole::Toolbar => "toolbar",
        UiRole::Dialog => "dialog",
    }
}

fn node_from_ui(node: &UiNode) -> Node<String> {
    let state = State {
        disabled: !node.enabled,
        focused: node.focused,
        secure: node.secure,
        seen: node.bounds.area() > 0,
        modal: node.role == UiRole::Dialog,
        ..Default::default()
    };
    Node {
        role: ui_role_to_script_role(node.role).into(),
        name: node.name.clone(),
        value: if node.secure {
            None
        } else {
            node.value.clone()
        },
        state,
        kids: Vec::new(),
        handle: node.ref_id.clone(),
    }
}

fn has_cycle(nodes: &[UiNode], start: usize) -> bool {
    let mut cursor = nodes[start].parent;
    let mut steps = 0usize;
    while let Some(p) = cursor {
        if p == start || p >= nodes.len() {
            return true;
        }
        steps += 1;
        if steps > nodes.len() {
            return true;
        }
        cursor = nodes[p].parent;
    }
    false
}

fn attach_children(
    idx: usize,
    nodes: &[UiNode],
    children_of: &[Vec<usize>],
) -> Node<String> {
    let mut built = node_from_ui(&nodes[idx]);
    for &child in &children_of[idx] {
        built.kids.push(attach_children(child, nodes, children_of));
    }
    built
}

pub fn tree_from_snapshot(snapshot: &UiTreeSnapshot) -> Node<String> {
    let n = snapshot.nodes.len();
    let mut children_of: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut top_level = Vec::new();
    for i in 0..n {
        match snapshot.nodes[i].parent {
            Some(p) if p < n && !has_cycle(&snapshot.nodes, i) => {
                children_of[p].push(i);
            }
            _ => top_level.push(i),
        }
    }
    if top_level.len() == 1 && snapshot.nodes[top_level[0]].role == UiRole::Window {
        return attach_children(top_level[0], &snapshot.nodes, &children_of);
    }
    let mut root = Node {
        role: "window".into(),
        name: if snapshot.window_title.is_empty() {
            snapshot.app_name.clone()
        } else {
            snapshot.window_title.clone()
        },
        value: None,
        state: State {
            seen: true,
            ..State::default()
        },
        kids: Vec::new(),
        handle: String::new(),
    };
    for idx in top_level {
        root.kids
            .push(attach_children(idx, &snapshot.nodes, &children_of));
    }
    root
}

pub struct OsBackendProvider {
    backend: Arc<dyn OsBackend>,
    mode: InputMode,
    target_app: Option<String>,
    secret_filler: Arc<dyn SecretFiller>,
    actor: Option<String>,
    last_snapshot: Option<UiTreeSnapshot>,
    clock_ms: u64,
    sleep_on_wait: bool,
}

impl OsBackendProvider {
    pub fn new(backend: Arc<dyn OsBackend>, mode: InputMode) -> Self {
        Self {
            backend,
            mode,
            target_app: None,
            secret_filler: Arc::new(DenyAllSecretFiller),
            actor: None,
            last_snapshot: None,
            clock_ms: 0,
            sleep_on_wait: false,
        }
    }

    pub fn with_target_app(mut self, app: impl Into<String>) -> Self {
        self.target_app = Some(app.into());
        self
    }

    pub fn with_secret_filler(mut self, filler: Arc<dyn SecretFiller>) -> Self {
        self.secret_filler = filler;
        self
    }

    pub fn with_actor(mut self, actor: impl Into<String>) -> Self {
        self.actor = Some(actor.into());
        self
    }

    pub fn with_real_sleep(mut self, enabled: bool) -> Self {
        self.sleep_on_wait = enabled;
        self
    }

    pub fn last_snapshot(&self) -> Option<&UiTreeSnapshot> {
        self.last_snapshot.as_ref()
    }

    fn exec(&self, cmd: &ActionCommand) -> Result<(), String> {
        let out = self
            .backend
            .execute(
                cmd,
                self.mode,
                self.last_snapshot.as_ref(),
                self.target_app.as_deref(),
            )
            .map_err(|e| e.to_string())?;
        if out.ok {
            return Ok(());
        }
        let reason = out.error.unwrap_or_else(|| "action failed".into());
        if out.outcome.is_unknown_after_dispatch() {
            return Err(format!("unknown_after_dispatch: {reason}"));
        }
        Err(reason)
    }
}

impl Provider for OsBackendProvider {
    type Handle = String;

    fn tree(&mut self) -> Node<Self::Handle> {
        match self.backend.capture_tree(self.target_app.as_deref(), 1500) {
            Ok(snap) => {
                let root = tree_from_snapshot(&snap);
                self.last_snapshot = Some(snap);
                root
            }
            Err(_) => Node::new("window", ""),
        }
    }

    fn check(&mut self, _kind: &str) -> Result<(), String> {
        Ok(())
    }

    fn press(&mut self, node: &Node<Self::Handle>) -> Result<(), String> {
        if node.handle.is_empty() {
            return Err("node has no backend handle".into());
        }
        self.exec(&ActionCommand::ClickRef {
            target_ref: node.handle.clone(),
            button: MouseButton::Left,
            count: 1,
        })
    }

    fn set(&mut self, node: &Node<Self::Handle>, text: &str) -> Result<(), String> {
        if node.handle.is_empty() {
            return Err("node has no backend handle".into());
        }
        self.exec(&ActionCommand::TypeRef {
            target_ref: node.handle.clone(),
            text: text.to_owned(),
        })
    }

    fn type_text(&mut self, text: &str) -> Result<(), String> {
        self.exec(&ActionCommand::Type {
            text: text.to_owned(),
        })
    }

    fn key(&mut self, name: &str, command: bool) -> Result<(), String> {
        let mut keys = Vec::new();
        if command {
            keys.push("cmd".into());
        }
        keys.push(name.to_owned());
        self.exec(&ActionCommand::Press { keys })
    }

    fn fill(&mut self, node: &Node<Self::Handle>, what: &str, place: &str) -> Result<(), String> {
        let slot = match what {
            "username" => SecretSlot::Username,
            "password" => SecretSlot::Password,
            "code" => SecretSlot::OneTimeCode,
            "magic_link" => SecretSlot::MagicLink,
            "passkey" => SecretSlot::Passkey,
            other => return Err(format!("unsupported secret slot: {other}")),
        };
        self.secret_filler
            .fill(&FillRequest {
                target: if node.handle.is_empty() {
                    node.name.clone()
                } else {
                    node.handle.clone()
                },
                slot,
                origin: place.to_owned(),
                actor: self.actor.clone(),
                run_id: None,
            })
            .map(|_| ())
            .map_err(|refusal| refusal.to_string())
    }

    fn passkey(&mut self, place: &str) -> Result<(), String> {
        self.secret_filler
            .arm_passkey(place, self.actor.as_deref())
            .map_err(|refusal| refusal.to_string())
    }

    fn scroll(&mut self, node: Option<&Node<Self::Handle>>, lines: i64) -> Result<(), String> {
        let pt = node
            .and_then(|n| {
                self.last_snapshot
                    .as_ref()?
                    .nodes
                    .iter()
                    .find(|u| u.ref_id == n.handle)
                    .map(|u| u.bounds.center())
            })
            .unwrap_or(sf_protocol::Point { x: 200, y: 200 });
        let dy = (lines.clamp(-50, 50) * 40) as i32;
        self.exec(&ActionCommand::Scroll {
            x: pt.x,
            y: pt.y,
            dx: 0,
            dy,
        })
    }

    fn wait(&mut self, ms: u64) -> bool {
        self.clock_ms = self.clock_ms.saturating_add(ms);
        if self.sleep_on_wait && ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        true
    }

    fn now_ms(&mut self) -> u64 {
        self.clock_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_os::{ExecOutcome, ScenarioBackend, ScenarioConfig};
    use sf_perception::stable_regression_hash;
    use sf_protocol::{Rect, Rung};

    fn nested_nodes() -> Vec<UiNode> {
        vec![
            UiNode {
                ref_id: "@e1".into(),
                role: UiRole::Window,
                name: "Settings".into(),
                value: None,
                bounds: Rect::new(0, 0, 800, 600),
                enabled: true,
                focused: false,
                secure: false,
                actions: vec![],
                children_count: 2,
                parent: None,
                depth: 0,
            },
            UiNode {
                ref_id: "@e2".into(),
                role: UiRole::Group,
                name: "Profile".into(),
                value: None,
                bounds: Rect::new(20, 20, 400, 200),
                enabled: true,
                focused: false,
                secure: false,
                actions: vec![],
                children_count: 2,
                parent: Some(0),
                depth: 1,
            },
            UiNode {
                ref_id: "@e3".into(),
                role: UiRole::TextField,
                name: "Nickname".into(),
                value: Some(String::new()),
                bounds: Rect::new(40, 50, 220, 32),
                enabled: true,
                focused: false,
                secure: false,
                actions: vec!["AXValue".into()],
                children_count: 0,
                parent: Some(1),
                depth: 2,
            },
            UiNode {
                ref_id: "@e4".into(),
                role: UiRole::Button,
                name: "Save".into(),
                value: None,
                bounds: Rect::new(40, 100, 100, 32),
                enabled: true,
                focused: false,
                secure: false,
                actions: vec!["AXPress".into()],
                children_count: 0,
                parent: Some(1),
                depth: 2,
            },
        ]
    }

    #[test]
    fn tree_from_snapshot_reconstructs_parent_hierarchy_and_passes_100_deterministic_runs() {
        let program = "set field \"Nickname\" in \"Profile\" to \"Alice\"\nexpect field \"Nickname\" in \"Profile\" = \"Alice\"\npress button \"Save\" in \"Profile\"";
        let mut baseline_hash = None;
        let mut baseline_log = None;

        for run_idx in 0..100u32 {
            let cfg = ScenarioConfig {
                app_name: "Settings".into(),
                window_title: "Settings".into(),
                pid: 2000 + run_idx,
                ..Default::default()
            };
            let backend = Arc::new(ScenarioBackend::new(cfg, nested_nodes()));
            let mut provider = OsBackendProvider::new(backend.clone(), InputMode::Background);
            let outcome = crate::run(program, &mut provider, &crate::Limits::default());
            assert!(outcome.ok, "run {run_idx} failed: {}", outcome.text);
            assert_eq!(outcome.done, 3);
            let final_snap = backend.capture_tree(None, 0).unwrap();
            let reg_hash = stable_regression_hash(&final_snap);
            match &baseline_hash {
                None => {
                    baseline_hash = Some(reg_hash);
                    baseline_log = Some(outcome.log);
                }
                Some(expected) => {
                    assert_eq!(&reg_hash, expected, "regression hash drifted on run {run_idx}");
                    assert_eq!(
                        &outcome.log,
                        baseline_log.as_ref().unwrap(),
                        "log drifted on run {run_idx}"
                    );
                }
            }
        }
    }

    #[test]
    fn provider_surfaces_unknown_after_dispatch_without_retrying() {
        let backend = Arc::new(ScenarioBackend::new(ScenarioConfig::default(), nested_nodes()));
        backend.push_outcome(ExecOutcome::unknown_after_dispatch(
            "AXPress",
            Some(Rung::AxAction),
            "ipc closed mid-dispatch",
        ));
        let mut provider = OsBackendProvider::new(backend.clone(), InputMode::Background);
        let outcome = crate::run(
            "press button \"Save\"",
            &mut provider,
            &crate::Limits::default(),
        );
        assert!(!outcome.ok);
        assert!(outcome.text.contains("unknown_after_dispatch"));
        assert_eq!(backend.executed_actions().len(), 1);
    }
}
