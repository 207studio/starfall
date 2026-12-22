use crate::adapter::ui_role_to_script_role;
use sf_protocol::{ActionCommand, UiTreeSnapshot};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptDraft {
    pub program: String,
    pub review_required: bool,
    pub exported_steps: usize,
    pub skipped_steps: Vec<String>,
}

fn is_sensitive_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "api_key",
        "apikey",
        "bearer ",
        "sk-",
        "ghp_",
        "otp",
        "비밀번호",
        "암호",
        "인증번호",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

fn quote(text: &str) -> String {
    let clean: String = text
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{clean}\"")
}

fn infer_role_from_tree(label: &str, tree: Option<&UiTreeSnapshot>) -> &'static str {
    let Some(tree) = tree else {
        return "button";
    };
    tree.nodes
        .iter()
        .find(|n| !n.secure && n.name.eq_ignore_ascii_case(label))
        .map(|n| ui_role_to_script_role(n.role))
        .unwrap_or("button")
}

fn resolve_ref(ref_id: &str, tree: Option<&UiTreeSnapshot>) -> Option<(&'static str, String)> {
    let node = tree?.nodes.iter().find(|n| n.ref_id == ref_id)?;
    if node.secure || node.name.trim().is_empty() || is_sensitive_text(&node.name) {
        return None;
    }
    Some((ui_role_to_script_role(node.role), node.name.clone()))
}

fn format_key_step(keys: &[String]) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let mut has_cmd = false;
    let mut main_key: Option<String> = None;
    for k in keys {
        let lower = k.trim().to_ascii_lowercase();
        match lower.as_str() {
            "cmd" | "command" | "meta" | "super" => has_cmd = true,
            "shift" | "alt" | "option" | "ctrl" | "control" => return None,
            "" => {}
            other => {
                if main_key.is_some() {
                    return None;
                }
                main_key = Some(other.to_owned());
            }
        }
    }
    let key = main_key?;
    if !key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    if has_cmd {
        Some(format!("key cmd+{key}"))
    } else {
        Some(format!("key {key}"))
    }
}

pub fn export_trace_draft(
    commands: &[ActionCommand],
    tree_hint: Option<&UiTreeSnapshot>,
) -> ScriptDraft {
    let mut lines = Vec::new();
    let mut skipped = Vec::new();

    for cmd in commands {
        match cmd {
            ActionCommand::FillSecret { .. } => {
                skipped.push("fill_secret omitted from deterministic draft".into());
            }
            ActionCommand::ClickTarget { target, .. } => {
                let t = target.trim();
                if t.is_empty() || t.starts_with('@') || is_sensitive_text(t) {
                    skipped.push("click_target omitted (missing or sensitive target)".into());
                } else {
                    let role = infer_role_from_tree(t, tree_hint);
                    lines.push(format!("press {role} {}", quote(t)));
                }
            }
            ActionCommand::ClickRef { target_ref, .. } => {
                if let Some((role, name)) = resolve_ref(target_ref, tree_hint) {
                    lines.push(format!("press {role} {}", quote(&name)));
                } else {
                    skipped.push("click_ref omitted (ephemeral ref without semantic label)".into());
                }
            }
            ActionCommand::TypeTarget { target, text }
            | ActionCommand::PasteTarget { target, text } => {
                let t = target.trim();
                if t.is_empty()
                    || t.starts_with('@')
                    || is_sensitive_text(t)
                    || is_sensitive_text(text)
                {
                    skipped.push("type_target omitted (sensitive or non-semantic target)".into());
                } else {
                    lines.push(format!("set field {} to {}", quote(t), quote(text)));
                }
            }
            ActionCommand::TypeRef { target_ref, text }
            | ActionCommand::PasteRef { target_ref, text } => {
                if is_sensitive_text(text) {
                    skipped.push("type_ref omitted (sensitive text)".into());
                } else if let Some((_, name)) = resolve_ref(target_ref, tree_hint) {
                    lines.push(format!("set field {} to {}", quote(&name), quote(text)));
                } else {
                    skipped.push("type_ref omitted (ephemeral ref without semantic label)".into());
                }
            }
            ActionCommand::Type { text } | ActionCommand::Paste { text } => {
                if text.is_empty() || is_sensitive_text(text) {
                    skipped.push("type omitted (empty or sensitive text)".into());
                } else {
                    lines.push(format!("type {}", quote(text)));
                }
            }
            ActionCommand::Press { keys } => {
                if let Some(line) = format_key_step(keys) {
                    lines.push(line);
                } else {
                    skipped.push("press omitted (unsupported key chord)".into());
                }
            }
            ActionCommand::Wait { ms } => {
                let clamped = (*ms).min(5_000);
                if clamped > 0 {
                    lines.push(format!("wait {clamped}"));
                }
            }
            ActionCommand::Done { .. }
            | ActionCommand::Note { .. }
            | ActionCommand::Say { .. }
            | ActionCommand::Screenshot
            | ActionCommand::Inspect { .. } => {}
            other => {
                skipped.push(format!("{} omitted from script draft", other.verb()));
            }
        }
    }

    ScriptDraft {
        exported_steps: lines.len(),
        program: lines.join("\n"),
        review_required: true,
        skipped_steps: skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Step, parse_program};
    use sf_protocol::{DisplayInfo, MouseButton, Rect, SecretSlot, UiNode, UiRole};

    #[test]
    fn export_trace_draft_produces_parseable_script_and_strips_all_secrets() {
        let tree = UiTreeSnapshot {
            epoch: 1,
            seq: 1,
            timestamp_ms: 0,
            app_name: "Directory".into(),
            app_pid: 42,
            window_title: "Contacts".into(),
            display: DisplayInfo::default(),
            nodes: vec![
                UiNode {
                    ref_id: "@e1".into(),
                    role: UiRole::SearchField,
                    name: "Search".into(),
                    value: None,
                    bounds: Rect::new(0, 0, 100, 30),
                    enabled: true,
                    focused: false,
                    secure: false,
                    actions: vec![],
                    children_count: 0,
                    parent: None,
                    depth: 0,
                },
                UiNode {
                    ref_id: "@e2".into(),
                    role: UiRole::Button,
                    name: "Find".into(),
                    value: None,
                    bounds: Rect::new(0, 0, 80, 30),
                    enabled: true,
                    focused: false,
                    secure: false,
                    actions: vec![],
                    children_count: 0,
                    parent: None,
                    depth: 0,
                },
                UiNode {
                    ref_id: "@e3".into(),
                    role: UiRole::TextField,
                    name: "Secret".into(),
                    value: None,
                    bounds: Rect::new(0, 0, 100, 30),
                    enabled: true,
                    focused: false,
                    secure: true,
                    actions: vec![],
                    children_count: 0,
                    parent: None,
                    depth: 0,
                },
            ],
            hash: String::new(),
        };
        let trace = vec![
            ActionCommand::TypeRef {
                target_ref: "@e1".into(),
                text: "Alice".into(),
            },
            ActionCommand::FillSecret {
                target: "@e3".into(),
                slot: SecretSlot::Password,
                origin: "example.com".into(),
            },
            ActionCommand::Type {
                text: "sk-CANARY-SECRET-12345".into(),
            },
            ActionCommand::ClickRef {
                target_ref: "@e2".into(),
                button: MouseButton::Left,
                count: 1,
            },
            ActionCommand::Press {
                keys: vec!["cmd".into(), "s".into()],
            },
            ActionCommand::Wait { ms: 250 },
        ];

        let draft = export_trace_draft(&trace, Some(&tree));
        assert!(draft.review_required);
        assert_eq!(draft.exported_steps, 4);
        assert_eq!(draft.skipped_steps.len(), 2);
        assert!(!draft.program.contains("CANARY"));
        assert!(!draft.program.contains("example.com"));
        assert!(!draft.skipped_steps.join("\n").contains("CANARY"));

        let parsed = parse_program(&draft.program);
        assert_eq!(parsed.len(), 4);
        assert!(parsed.iter().all(|s| !matches!(s, Step::Bad { .. })));
    }
}
