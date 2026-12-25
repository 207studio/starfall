use crate::locate::named;
use crate::text::quote;
use sf_protocol::{ActionCommand, MouseButton, UiRole, UiTreeSnapshot, is_sensitive_hint};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptDraft {
    pub program: String,
    pub review_required: bool,
    pub exported_steps: usize,
    pub skipped_steps: Vec<String>,
}

fn ui_role_to_script_role(role: UiRole) -> Option<&'static str> {
    Some(match role {
        UiRole::Window => "window",
        UiRole::Button => "button",
        UiRole::TextField | UiRole::TextArea | UiRole::SearchField => "field",
        UiRole::Link => "link",
        UiRole::MenuItem | UiRole::ListItem => "item",
        UiRole::Tab => "tab",
        UiRole::CheckBox => "check",
        UiRole::RadioButton => "radio",
        UiRole::ComboBox => "popup",
        UiRole::List => "list",
        UiRole::StaticText => "text",
        UiRole::Image => "image",
        UiRole::Group => "group",
        UiRole::ScrollArea => "region",
        UiRole::Toolbar => "toolbar",
        UiRole::Dialog => "dialog",
        UiRole::Unknown => return None,
    })
}

fn infer_role_from_tree(label: &str, tree: Option<&UiTreeSnapshot>) -> Option<&'static str> {
    tree?
        .nodes
        .iter()
        .find(|n| !n.secure && n.name.eq_ignore_ascii_case(label))
        .and_then(|n| ui_role_to_script_role(n.role))
}

fn resolve_ref(
    ref_id: &str,
    tree: Option<&UiTreeSnapshot>,
) -> Option<(Option<&'static str>, String)> {
    let node = tree?.nodes.iter().find(|n| n.ref_id == ref_id)?;
    if node.secure || node.name.trim().is_empty() || is_sensitive_hint(&node.name) {
        return None;
    }
    Some((ui_role_to_script_role(node.role), node.name.clone()))
}

fn selects_secure(target: &str, tree: Option<&UiTreeSnapshot>) -> bool {
    tree.is_some_and(|tree| {
        tree.nodes
            .iter()
            .any(|n| n.secure && (n.ref_id == target || named(&n.name, target, false)))
    })
}

fn press_line(role: Option<&str>, name: &str) -> String {
    match role {
        Some(role) => format!("press {role} {}", quote(name)),
        None => format!("press {}", quote(name)),
    }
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
    let mut secure_focus = false;

    for cmd in commands {
        match cmd {
            ActionCommand::ClickRef {
                target_ref: target, ..
            }
            | ActionCommand::FocusRef { target_ref: target }
            | ActionCommand::ClickTarget { target, .. }
            | ActionCommand::FocusTarget { target }
            | ActionCommand::TypeRef {
                target_ref: target, ..
            }
            | ActionCommand::PasteRef {
                target_ref: target, ..
            }
            | ActionCommand::TypeTarget { target, .. }
            | ActionCommand::PasteTarget { target, .. } => {
                secure_focus = selects_secure(target.trim(), tree_hint);
            }
            _ => {}
        }
        match cmd {
            ActionCommand::FillSecret { .. } => {
                skipped.push("fill_secret omitted from deterministic draft".into());
            }
            ActionCommand::ClickRef { button, count, .. }
            | ActionCommand::ClickTarget { button, count, .. }
                if (*button, *count) != (MouseButton::Left, 1) =>
            {
                skipped.push(format!("{} omitted (not a single left click)", cmd.verb()));
            }
            ActionCommand::ClickTarget { target, .. } => {
                let t = target.trim();
                if t.is_empty() || t.starts_with('@') || is_sensitive_hint(t) {
                    skipped.push("click_target omitted (missing or sensitive target)".into());
                } else {
                    lines.push(press_line(infer_role_from_tree(t, tree_hint), t));
                }
            }
            ActionCommand::ClickRef { target_ref, .. } => {
                if let Some((role, name)) = resolve_ref(target_ref, tree_hint) {
                    lines.push(press_line(role, &name));
                } else {
                    skipped.push("click_ref omitted (ephemeral ref without semantic label)".into());
                }
            }
            ActionCommand::TypeTarget { target, text }
            | ActionCommand::PasteTarget { target, text } => {
                let t = target.trim();
                if t.is_empty()
                    || t.starts_with('@')
                    || secure_focus
                    || is_sensitive_hint(t)
                    || is_sensitive_hint(text)
                {
                    skipped.push("type_target omitted (sensitive or non-semantic target)".into());
                } else {
                    lines.push(format!("set field {} to {}", quote(t), quote(text)));
                }
            }
            ActionCommand::TypeRef { target_ref, text }
            | ActionCommand::PasteRef { target_ref, text } => {
                if secure_focus || is_sensitive_hint(text) {
                    skipped.push("type_ref omitted (sensitive text)".into());
                } else if let Some((_, name)) = resolve_ref(target_ref, tree_hint) {
                    lines.push(format!("set field {} to {}", quote(&name), quote(text)));
                } else {
                    skipped.push("type_ref omitted (ephemeral ref without semantic label)".into());
                }
            }
            ActionCommand::Type { text } | ActionCommand::Paste { text } => {
                if text.is_empty() || secure_focus || is_sensitive_hint(text) {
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
    use crate::{Node, Step, parse_locator, parse_program, resolve};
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

    fn tree(nodes: &[(&str, UiRole, &str, bool)]) -> UiTreeSnapshot {
        UiTreeSnapshot {
            epoch: 1,
            seq: 1,
            timestamp_ms: 0,
            app_name: "App".into(),
            app_pid: 1,
            window_title: "App".into(),
            display: DisplayInfo::default(),
            nodes: nodes
                .iter()
                .map(|&(ref_id, role, name, secure)| UiNode {
                    ref_id: ref_id.into(),
                    role,
                    name: name.into(),
                    value: None,
                    bounds: Rect::new(0, 0, 10, 10),
                    enabled: true,
                    focused: false,
                    secure,
                    actions: vec![],
                    children_count: 0,
                    parent: None,
                    depth: 0,
                })
                .collect(),
            hash: String::new(),
        }
    }

    fn click(target: &str, button: MouseButton, count: u8) -> ActionCommand {
        ActionCommand::ClickTarget {
            target: target.into(),
            button,
            count,
        }
    }

    #[test]
    fn quoted_strings_survive_the_round_trip_through_the_parser() {
        let (name, text) = (r#"Save "x""#, "C:\\new \"q\"\nnext\\");
        let draft = export_trace_draft(
            &[
                click(name, MouseButton::Left, 1),
                ActionCommand::TypeTarget {
                    target: name.into(),
                    text: text.into(),
                },
                ActionCommand::Type {
                    text: r"C:\new".into(),
                },
            ],
            None,
        );
        let steps = parse_program(&draft.program);
        assert!(
            matches!(&steps[0], Step::Press { loc, .. } if loc.name.as_deref() == Some(name)),
            "{steps:?}"
        );
        assert!(
            matches!(&steps[1], Step::Set { loc, text: held, .. } if loc.name.as_deref() == Some(name) && held == text),
            "{steps:?}"
        );
        assert!(
            matches!(&steps[2], Step::Type { text: held, .. } if held == r"C:\new"),
            "{steps:?}"
        );
        let mut window = Node::<()>::new("window", "w");
        window.kids = vec![Node::new("button", name)];
        assert!(resolve(&window, steps[0].loc().unwrap()).is_ok());
    }

    #[test]
    fn only_a_single_left_click_is_replayable_and_an_unknown_role_is_left_out() {
        let tree = tree(&[
            ("@e1", UiRole::MenuItem, "Copy", false),
            ("@e2", UiRole::Unknown, "Blob", false),
        ]);
        let draft = export_trace_draft(
            &[
                click("Copy", MouseButton::Right, 1),
                click("Copy", MouseButton::Left, 2),
                ActionCommand::ClickRef {
                    target_ref: "@e1".into(),
                    button: MouseButton::Middle,
                    count: 1,
                },
                click("Copy", MouseButton::Left, 1),
                ActionCommand::ClickRef {
                    target_ref: "@e2".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                click("Elsewhere", MouseButton::Left, 1),
            ],
            Some(&tree),
        );
        assert_eq!(
            draft.program,
            "press item \"Copy\"\npress \"Blob\"\npress \"Elsewhere\""
        );
        assert_eq!(draft.skipped_steps.len(), 3);
        assert!(parse_locator("\"Blob\"").is_some_and(|loc| loc.role.is_none()));
    }

    #[test]
    fn text_bound_for_a_secure_node_is_never_exported() {
        let tree = tree(&[
            ("@e1", UiRole::TextField, "Key", true),
            ("@e2", UiRole::TextField, "City", false),
        ]);
        let canary = || "hunter2".to_string();
        let selectors = [
            ActionCommand::ClickRef {
                target_ref: "@e1".into(),
                button: MouseButton::Left,
                count: 1,
            },
            ActionCommand::FocusRef {
                target_ref: "@e1".into(),
            },
            click("Key", MouseButton::Left, 1),
            ActionCommand::FocusTarget {
                target: "Key".into(),
            },
        ];
        for selector in selectors {
            for typing in [
                ActionCommand::Type { text: canary() },
                ActionCommand::Paste { text: canary() },
            ] {
                let draft = export_trace_draft(&[selector.clone(), typing], Some(&tree));
                assert!(!draft.program.contains("hunter2"), "{}", draft.program);
                assert!(
                    draft
                        .skipped_steps
                        .iter()
                        .any(|why| why.starts_with("type omitted")),
                    "{draft:?}"
                );
            }
        }
        for typing in [
            ActionCommand::TypeTarget {
                target: "Key".into(),
                text: canary(),
            },
            ActionCommand::PasteTarget {
                target: "Key".into(),
                text: canary(),
            },
        ] {
            let draft = export_trace_draft(&[typing], Some(&tree));
            assert!(
                draft.program.is_empty() && draft.skipped_steps.len() == 1,
                "{draft:?}"
            );
        }
        let elsewhere = [
            click("City", MouseButton::Left, 1),
            ActionCommand::Type { text: canary() },
        ];
        for hint in [Some(&tree), None] {
            assert!(
                export_trace_draft(&elsewhere, hint)
                    .program
                    .contains("hunter2")
            );
        }
    }
}
