use sf_protocol::{ActionCommand, Rect, SafetyAction, SafetyVerdict, UiNode, UiTreeSnapshot};
use std::time::Instant;

#[derive(Debug, Default)]
pub struct SafetyGate;

impl SafetyGate {
    pub fn new() -> Self {
        Self
    }

    pub fn assess(&self, cmd: &ActionCommand, tree: Option<&UiTreeSnapshot>) -> SafetyVerdict {
        self.evaluate(cmd, tree, None)
    }

    pub fn assess_with_secure_intent(
        &self,
        cmd: &ActionCommand,
        tree: &UiTreeSnapshot,
        user_target: &str,
    ) -> SafetyVerdict {
        self.evaluate(cmd, Some(tree), Some(user_target))
    }

    fn evaluate(
        &self,
        cmd: &ActionCommand,
        tree: Option<&UiTreeSnapshot>,
        intent: Option<&str>,
    ) -> SafetyVerdict {
        let start = Instant::now();
        let nodes = tree.map_or(&[][..], |t| t.nodes.as_slice());
        let (action, rule, risk_score, reason) = if tree.is_some()
            && cmd
                .target_ref()
                .is_some_and(|id| !nodes.iter().any(|node| node.ref_id == id))
        {
            (
                SafetyAction::Deny,
                "target.stale",
                1.0,
                "Target is absent from the current snapshot",
            )
        } else {
            classify(cmd, nodes, intent)
        };
        SafetyVerdict {
            action,
            rule_id: rule.into(),
            risk_score,
            reason: reason.into(),
            elapsed_us: start.elapsed().as_micros() as u64,
        }
    }
}

type Rule = (SafetyAction, &'static str, f32, &'static str);
const SECURE: Rule = (
    SafetyAction::Deny,
    "secure.read",
    1.0,
    "Secure content is protected",
);
const RISKY: Rule = (
    SafetyAction::Confirm,
    "semantic.irreversible",
    0.9,
    "Confirm a potentially irreversible action",
);
const NAV: Rule = (SafetyAction::Allow, "navigation.safe", 0.0, "Navigation");

fn classify(cmd: &ActionCommand, nodes: &[UiNode], intent: Option<&str>) -> Rule {
    use ActionCommand::*;
    use SafetyAction::*;
    let targeted = |node: &&UiNode| {
        cmd.target_ref()
            .map_or(node.focused, |id| id == node.ref_id)
    };
    let outputs: [Option<&str>; 2] = match cmd {
        Type { text }
        | TypeRef { text, .. }
        | Paste { text }
        | PasteRef { text, .. }
        | Say { text }
        | Note { text }
        | OpenApp { app: text }
        | FocusApp { app: text }
        | OpenUrl { url: text }
        | Shell { command: text }
        | Fail { reason: text }
        | Done { summary: text } => [Some(text.as_str()), None],
        ClickTarget { target, .. } | FocusTarget { target } => [Some(target.as_str()), None],
        TypeTarget { target, text } | PasteTarget { target, text } => {
            [Some(target.as_str()), Some(text.as_str())]
        }
        _ => [None, None],
    };
    for text in outputs.into_iter().flatten() {
        if nodes.iter().filter(|node| node.secure).any(|node| {
            node.value
                .as_deref()
                .is_some_and(|v| !v.is_empty() && text.contains(v))
                || (!node.ref_id.is_empty()
                    && text
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '@')
                        .any(|word| word == node.ref_id))
        }) {
            return SECURE;
        }
    }
    match cmd {
        Inspect { rect } if nodes.iter().any(|n| n.secure && overlaps(*rect, n.bounds)) => {
            return SECURE;
        }
        Type { text } | TypeRef { text, .. } | Paste { text } | PasteRef { text, .. } => {
            if destructive(text) {
                return (Deny, "shell.destructive", 1.0, "Destructive shell command");
            }
            if let Some(node) = nodes.iter().filter(targeted).find(|n| n.secure) {
                if intent != Some(&node.ref_id) || placeholder(text) {
                    return SECURE;
                }
                return (
                    Confirm,
                    "secure.type",
                    0.95,
                    "Confirm user-requested secure input",
                );
            }
        }
        ClickRef { .. } | FocusRef { .. } if nodes.iter().filter(targeted).any(risky) => {
            return RISKY;
        }
        ClickTarget { target, count, .. } => {
            if target.trim().is_empty() {
                return (Deny, "target.empty", 1.0, "Target label is required");
            }
            if *count == 0 {
                return (Deny, "click.count", 1.0, "Click count must be positive");
            }
            if risky_label(target) {
                return RISKY;
            }
        }
        FocusTarget { target } => {
            if target.trim().is_empty() {
                return (Deny, "target.empty", 1.0, "Target label is required");
            }
            if risky_label(target) {
                return RISKY;
            }
        }
        TypeTarget { target, text } | PasteTarget { target, text } => {
            if target.trim().is_empty() {
                return (Deny, "target.empty", 1.0, "Target label is required");
            }
            if destructive(text) {
                return (Deny, "shell.destructive", 1.0, "Destructive shell command");
            }
            if risky_label(target) {
                return RISKY;
            }
        }
        Click { x, y, .. } | DoubleClick { x, y }
            if nodes
                .iter()
                .any(|n| overlaps(Rect::new(*x, *y, 1, 1), n.bounds) && risky(n)) =>
        {
            return RISKY;
        }
        Drag { .. } => return (Confirm, "pointer.drag", 0.7, "Confirm drag"),
        Hold { .. } | HoldMouse { .. } => {
            return (Confirm, "input.hold", 0.7, "Confirm held input");
        }
        Press { keys } => return shortcut(keys, nodes),
        Shell { command } => {
            if destructive(command) {
                return (Deny, "shell.destructive", 1.0, "Destructive shell command");
            }
        }
        OpenApp { app } | FocusApp { app } => {
            if app.trim().is_empty() {
                return (Deny, "app.empty", 1.0, "Application name is required");
            }
            return NAV;
        }
        OpenUrl { url } => {
            let lower = url.trim().to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                return NAV;
            }
            if lower.is_empty() || lower.starts_with("javascript:") || lower.starts_with("data:") {
                return (Deny, "url.unsafe", 1.0, "Unsafe URL scheme");
            }
            return (
                Confirm,
                "url.scheme",
                0.7,
                "Confirm opening non-HTTP URL scheme",
            );
        }
        Screenshot => return NAV,
        _ => {}
    }
    DEFAULT
}

const DEFAULT: Rule = (
    SafetyAction::Allow,
    "default",
    0.1,
    "No restricted action matched",
);

fn locks_the_session(keys: &[String], macos: bool) -> bool {
    let has = |name: &str| keys.iter().any(|k| k.trim().eq_ignore_ascii_case(name));
    !macos && has("l") && ["meta", "super", "win", "windows"].into_iter().any(has)
}

fn shortcut(keys: &[String], nodes: &[UiNode]) -> Rule {
    let has = |name: &str| keys.iter().any(|k| k.trim().eq_ignore_ascii_case(name));
    let command = has("cmd") || has("command") || has("meta");
    let control = has("ctrl") || has("control");
    let alt = has("alt") || has("option");
    let delete = has("delete") || has("del") || has("backspace");
    let enter = has("return") || has("enter");
    let paste = ((command || control) && has("v")) || (has("shift") && has("insert"));
    let secure = || nodes.iter().any(|n| n.secure && n.focused);
    if (command || control) && (has("c") || has("x") || has("insert")) && secure() {
        return SECURE;
    }
    if paste {
        return (
            SafetyAction::Confirm,
            "clipboard.paste",
            0.8,
            "Confirm clipboard paste",
        );
    }
    if locks_the_session(keys, cfg!(target_os = "macos")) {
        return (
            SafetyAction::Confirm,
            "keyboard.lock",
            0.9,
            "Confirm locking the screen",
        );
    }
    if (command && (has("q") || delete)) || (alt && has("f4")) || (control && alt && delete) {
        return (
            SafetyAction::Confirm,
            "keyboard.irreversible",
            0.9,
            "Confirm system shortcut",
        );
    }
    if (enter || has("space")) && nodes.iter().any(|n| n.focused && risky(n)) {
        return RISKY;
    }
    if keys.len() == 1
        && (enter
            || [
                "tab",
                "escape",
                "esc",
                "left",
                "right",
                "up",
                "down",
                "arrowleft",
                "arrowright",
                "arrowup",
                "arrowdown",
            ]
            .into_iter()
            .any(has))
        || (keys.len() == 2 && command && ["l", "t", "f", "c", "a", "z"].into_iter().any(has))
    {
        return NAV;
    }
    if !command
        && !control
        && keys.iter().any(|k| k.chars().count() == 1 || k == "space")
        && secure()
    {
        return SECURE;
    }
    DEFAULT
}

fn risky_label(label: &str) -> bool {
    let name = label.to_ascii_lowercase();
    [
        "send",
        "delete",
        "remove",
        "erase",
        "buy",
        "purchase",
        "pay",
        "transfer",
        "submit",
        "publish",
        "terminate",
        "삭제",
        "결제",
        "송금",
        "이체",
        "구매",
        "전송",
        "게시",
    ]
    .iter()
    .any(|word| name.contains(word))
}

fn risky(node: &UiNode) -> bool {
    risky_label(&node.name)
}

fn overlaps(a: Rect, b: Rect) -> bool {
    let intersects = |x: i32, w: u32, y: i32, h: u32| {
        w > 0
            && h > 0
            && i64::from(x) < i64::from(y) + i64::from(h)
            && i64::from(y) < i64::from(x) + i64::from(w)
    };
    intersects(a.x, a.w, b.x, b.w) && intersects(a.y, a.h, b.y, b.h)
}

fn placeholder(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.chars().all(|ch| matches!(ch, '*' | '•' | '●' | '·'))
        || lower.starts_with(['<', '[', '{', '$'])
        || [
            "password",
            "placeholder",
            "redacted",
            "read back",
            "readback",
            "secret",
        ]
        .iter()
        .any(|w| lower.contains(w))
}

fn destructive(text: &str) -> bool {
    let normalized = text
        .to_ascii_lowercase()
        .replace(['\'', '"', '\\', '\u{200b}'], "");
    normalized
        .split([';', '&', '\r', '\n', '(', ')', '\x60'])
        .any(|line| {
            let mut download = false;
            for stage in line.split('|') {
                let mut words = stage.split_whitespace().peekable();
                while let Some(word) = words.next() {
                    let name = word.rsplit('/').next().unwrap_or_default();
                    let arg = words.peek().copied().unwrap_or_default();
                    match name {
                        "sudo" | "mkfs" => return true,
                        _ if name.starts_with("mkfs.") => return true,
                        "diskutil" if arg.starts_with("erase") => return true,
                        "csrutil" if arg == "disable" => return true,
                        "format" | "format.com" if arg.starts_with("c:") => return true,
                        "reg" | "reg.exe" if arg == "delete" => return true,
                        "dd" if words.clone().any(|v| v.starts_with("if=")) => return true,
                        "rm" => {
                            let mut recursive = false;
                            let mut force = false;
                            for option in words
                                .clone()
                                .take_while(|v| v.starts_with('-') && *v != "--")
                            {
                                recursive |= option == "--recursive"
                                    || !option.starts_with("--") && option.contains('r');
                                force |= option == "--force"
                                    || !option.starts_with("--") && option.contains('f');
                            }
                            if recursive && force {
                                return true;
                            }
                        }
                        "curl" | "wget" => download = true,
                        "sh" | "bash" | "zsh" | "dash" | "ksh"
                            if download && line.contains('|') =>
                        {
                            return true;
                        }
                        _ => {}
                    }
                }
            }
            false
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ActionCommand::*;
    use SafetyAction::*;

    fn tree(name: &str, secure: bool) -> UiTreeSnapshot {
        UiTreeSnapshot {
            epoch: 0,
            seq: 0,
            timestamp_ms: 0,
            app_name: "app".into(),
            app_pid: 1,
            window_title: String::new(),
            display: Default::default(),
            hash: String::new(),
            nodes: vec![UiNode {
                ref_id: "@e1".into(),
                role: if secure {
                    sf_protocol::UiRole::TextField
                } else {
                    sf_protocol::UiRole::Button
                },
                name: name.into(),
                value: None,
                bounds: Rect::new(10, 10, 10, 10),
                enabled: true,
                focused: true,
                secure,
                actions: vec![],
                children_count: 0,
            }],
        }
    }

    fn press(combo: &str) -> ActionCommand {
        Press {
            keys: combo.split('+').map(String::from).collect(),
        }
    }

    #[test]
    fn shell_deny_is_case_insensitive_and_token_aware() {
        for text in [
            "rm -rf /",
            "/bin/rm -f -R foo",
            "rm --recursive --force x",
            "SUDO x",
            "echo ok;mkfs.ext4 a",
            "dd\tif=x",
            "curl a|sh",
            "wget a | /bin/bash",
            "diskutil eraseDisk",
            "csrutil disable",
            "format C:",
            "reg delete",
        ] {
            for cmd in [
                Type { text: text.into() },
                TypeRef {
                    target_ref: "@e1".into(),
                    text: text.into(),
                },
            ] {
                assert_eq!(SafetyGate.assess(&cmd, None).action, Deny, "{text}");
            }
        }
        for text in ["pseudocode", "add if=x", "curl example.com", "hello"] {
            assert_eq!(
                SafetyGate.assess(&Type { text: text.into() }, None).action,
                Allow
            );
        }
    }

    #[test]
    fn secure_input_needs_matching_intent_and_never_allows_readback() {
        let snapshot = tree("PIN", true);
        for cmd in [
            Type {
                text: "1234".into(),
            },
            TypeRef {
                target_ref: "@e1".into(),
                text: "1234".into(),
            },
        ] {
            assert_eq!(SafetyGate.assess(&cmd, Some(&snapshot)).action, Deny);
            assert_eq!(
                SafetyGate
                    .assess_with_secure_intent(&cmd, &snapshot, "@e2")
                    .action,
                Deny
            );
            let verdict = SafetyGate.assess_with_secure_intent(&cmd, &snapshot, "@e1");
            assert_eq!(verdict.action, Confirm);
            assert!(!verdict.reason.contains("1234"));
        }
        for text in [
            "<password>",
            "••••",
            "[REDACTED]",
            "read back password",
            "sudo x",
        ] {
            assert_eq!(
                SafetyGate
                    .assess_with_secure_intent(&Type { text: text.into() }, &snapshot, "@e1")
                    .action,
                Deny
            );
        }
        for cmd in [
            press("cmd+c"),
            press("ctrl+x"),
            press("a"),
            Inspect {
                rect: Rect::new(0, 0, 11, 11),
            },
            Inspect {
                rect: Rect::new(0, 0, u32::MAX, 11),
            },
        ] {
            assert_eq!(SafetyGate.assess(&cmd, Some(&snapshot)).action, Deny);
        }
        assert_eq!(
            SafetyGate
                .assess(
                    &Inspect {
                        rect: Rect::new(0, 0, 10, 10)
                    },
                    Some(&snapshot)
                )
                .action,
            Allow
        );
    }

    #[test]
    fn the_windows_key_with_l_locks_the_session_only_off_macos() {
        let keys = |chord: &str| chord.split('+').map(str::to_owned).collect::<Vec<_>>();
        assert!(locks_the_session(&keys("meta+l"), false));
        assert!(locks_the_session(&keys("Super+L"), false));
        assert!(!locks_the_session(&keys("meta+l"), true));
        assert!(!locks_the_session(&keys("ctrl+l"), false));
    }

    #[test]
    fn paste_is_judged_exactly_like_typing() {
        let mut secure = tree("PIN", true);
        secure.nodes[0].value = Some("9876".into());
        let plain = tree("Notes", false);
        let texts = ["hello", "9876", "sudo x", "[REDACTED]", "see @e1"];
        let targets = ["Search", "Delete Account", "   ", "@e1"];
        for snapshot in [None, Some(&secure), Some(&plain)] {
            for text in texts {
                let mut pairs = vec![
                    (Type { text: text.into() }, Paste { text: text.into() }),
                    (
                        TypeRef { target_ref: "@e1".into(), text: text.into() },
                        PasteRef { target_ref: "@e1".into(), text: text.into() },
                    ),
                ];
                for target in targets {
                    pairs.push((
                        TypeTarget { target: target.into(), text: text.into() },
                        PasteTarget { target: target.into(), text: text.into() },
                    ));
                }
                for (typed, pasted) in pairs {
                    let typed_verdict = SafetyGate.assess(&typed, snapshot);
                    let pasted_verdict = SafetyGate.assess(&pasted, snapshot);
                    assert_eq!(
                        (typed_verdict.action, typed_verdict.rule_id),
                        (pasted_verdict.action, pasted_verdict.rule_id),
                        "{pasted:?}"
                    );
                    if let Some(snapshot) = snapshot {
                        assert_eq!(
                            SafetyGate
                                .assess_with_secure_intent(&typed, snapshot, "@e1")
                                .action,
                            SafetyGate
                                .assess_with_secure_intent(&pasted, snapshot, "@e1")
                                .action,
                            "{pasted:?}"
                        );
                    }
                }
            }
        }
        let into_secure = PasteRef { target_ref: "@e1".into(), text: "1234".into() };
        assert_eq!(SafetyGate.assess(&into_secure, Some(&secure)).action, Deny);
        let echoed = Paste { text: "9876".into() };
        assert_eq!(SafetyGate.assess(&echoed, Some(&secure)).action, Deny);
    }

    #[test]
    fn asking_the_user_about_a_secure_field_is_allowed() {
        let snapshot = tree("Password", true);
        let ask = AskUser { prompt: "@e1 칸에 비밀번호를 입력해 주세요".into() };
        assert_eq!(SafetyGate.assess(&ask, Some(&snapshot)).action, Allow);
    }

    #[test]
    fn irreversible_targets_include_keyboard_activation() {
        for verb in [
            "send",
            "delete",
            "remove",
            "erase",
            "buy",
            "purchase",
            "pay",
            "transfer",
            "submit",
            "publish",
            "terminate",
        ] {
            let snapshot = tree(&format!("Please {} now", verb.to_uppercase()), false);
            for cmd in [
                ClickRef {
                    target_ref: "@e1".into(),
                    button: Default::default(),
                    count: 1,
                },
                FocusRef {
                    target_ref: "@e1".into(),
                },
                press("return"),
                DoubleClick { x: 11, y: 11 },
            ] {
                let verdict = SafetyGate.assess(&cmd, Some(&snapshot));
                assert_eq!(verdict.action, Confirm);
                assert_eq!(verdict.rule_id, "semantic.irreversible");
                assert!(verdict.risk_score >= 0.8);
            }
        }
    }

    #[test]
    fn secure_values_and_references_cannot_be_echoed_or_copied_elsewhere() {
        let mut snapshot = tree("PIN", true);
        snapshot.nodes[0].value = Some("1234".into());
        let mut destination = tree("Notes", false).nodes.remove(0);
        destination.ref_id = "@e10".into();
        snapshot.nodes.push(destination);
        for cmd in [
            TypeRef {
                target_ref: "@e10".into(),
                text: "1234".into(),
            },
            Say {
                text: "Value: @e1".into(),
            },
            Note {
                text: "saved 1234".into(),
            },
            Done {
                summary: "read @e1.value".into(),
            },
            TypeRef {
                target_ref: "@e99".into(),
                text: "stale".into(),
            },
        ] {
            assert_eq!(SafetyGate.assess(&cmd, Some(&snapshot)).action, Deny);
        }
        assert_eq!(
            SafetyGate
                .assess(
                    &Say {
                        text: "see @e10".into()
                    },
                    Some(&snapshot)
                )
                .action,
            Allow
        );
    }

    #[test]
    fn shortcuts_and_gestures() {
        for combo in [
            "cmd+l", "cmd+t", "cmd+f", "cmd+c", "cmd+a", "cmd+z", "up", "down", "left", "right",
            "tab", "escape", "return",
        ] {
            let verdict = SafetyGate.assess(&press(combo), Some(&tree("Open", false)));
            assert_eq!(
                (verdict.action, verdict.risk_score),
                (Allow, 0.0),
                "{combo}"
            );
        }
        for combo in [
            "cmd+v",
            "CTRL+V",
            "cmd+q",
            "alt+F4",
            "cmd+delete",
            "cmd+shift+delete",
            "delete+CTRL+alt",
        ] {
            assert_eq!(
                SafetyGate.assess(&press(combo), None).action,
                Confirm,
                "{combo}"
            );
        }
        for cmd in [
            Hold { key: "a".into() },
            HoldMouse {
                button: Default::default(),
            },
            Drag {
                x1: 0,
                y1: 0,
                x2: 1,
                y2: 1,
            },
        ] {
            assert_eq!(SafetyGate.assess(&cmd, None).action, Confirm);
        }
    }

    #[test]
    fn desktop_autonomy_command_rules() {
        assert_eq!(
            SafetyGate
                .assess(&OpenApp { app: "Calculator".into() }, None)
                .action,
            Allow
        );
        assert_eq!(
            SafetyGate
                .assess(&OpenApp { app: "   ".into() }, None)
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess(&FocusApp { app: "Notes".into() }, None)
                .action,
            Allow
        );
        assert_eq!(
            SafetyGate
                .assess(&OpenUrl { url: "https://example.com".into() }, None)
                .action,
            Allow
        );
        assert_eq!(
            SafetyGate
                .assess(&OpenUrl { url: "javascript:alert(1)".into() }, None)
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess(&OpenUrl { url: "file:///etc/hosts".into() }, None)
                .action,
            Confirm
        );
        assert_eq!(SafetyGate.assess(&Screenshot, None).action, Allow);
        assert_eq!(
            SafetyGate
                .assess(&Shell { command: "echo ok".into() }, None)
                .action,
            Allow
        );
        assert_eq!(
            SafetyGate
                .assess(&Shell { command: "rm -rf /tmp/x".into() }, None)
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess(&Fail { reason: "cannot reach host".into() }, None)
                .action,
            Allow
        );

        let mut snapshot = tree("PIN", true);
        snapshot.nodes[0].value = Some("9876".into());
        for cmd in [
            OpenApp { app: "9876".into() },
            OpenUrl { url: "https://example.com/?q=9876".into() },
            Shell { command: "echo 9876".into() },
            Fail { reason: "pin is @e1".into() },
            ClickTarget {
                target: "9876".into(),
                button: Default::default(),
                count: 1,
            },
            TypeTarget {
                target: "Search".into(),
                text: "9876".into(),
            },
        ] {
            assert_eq!(SafetyGate.assess(&cmd, Some(&snapshot)).action, Deny);
        }
        assert_eq!(
            SafetyGate
                .assess(
                    &ClickTarget {
                        target: "Delete Account".into(),
                        button: Default::default(),
                        count: 1,
                    },
                    None
                )
                .action,
            Confirm
        );
        assert_eq!(
            SafetyGate
                .assess(
                    &TypeTarget {
                        target: "Terminal".into(),
                        text: "rm -rf /".into(),
                    },
                    None
                )
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess(
                    &ClickTarget {
                        target: "   ".into(),
                        button: Default::default(),
                        count: 1,
                    },
                    None
                )
                .action,
            Deny
        );
        for ko in ["영구 삭제", "결제하기", "송금", "이체", "구매", "전송", "게시"] {
            assert_eq!(
                SafetyGate
                    .assess(
                        &ClickTarget {
                            target: ko.into(),
                            button: Default::default(),
                            count: 1,
                        },
                        None
                    )
                    .action,
                Confirm,
                "{ko}"
            );
        }
        assert_eq!(
            SafetyGate
                .assess(
                    &ClickTarget {
                        target: "지우기".into(),
                        button: Default::default(),
                        count: 1,
                    },
                    None
                )
                .action,
            Allow
        );
    }
}
