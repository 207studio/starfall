use crate::{effect::classify_effect_label, effect::words, instruction::Instruction, shell};
use sf_protocol::{
    ActionCommand, EffectClass, Key, Platform, Rect, SafetyAction, SafetyVerdict, UiNode,
    UiTreeSnapshot,
};
use std::time::Instant;

const HOST: Platform = if cfg!(target_os = "macos") {
    Platform::MacOs
} else if cfg!(target_os = "windows") {
    Platform::Windows
} else {
    Platform::Linux
};

#[derive(Debug, Clone, Default)]
pub struct UserIntent<'a> {
    pub instruction: Option<&'a str>,
    pub annotated_targets: &'a [String],
    pub annotated_regions: &'a [Rect],
    pub bot_authored: bool,
}

#[derive(Debug, Default)]
pub struct SafetyGate;

impl SafetyGate {
    pub fn new() -> Self {
        Self
    }

    pub fn assess(&self, cmd: &ActionCommand, tree: Option<&UiTreeSnapshot>) -> SafetyVerdict {
        self.evaluate(cmd, tree, &UserIntent::default(), HOST)
    }

    pub fn assess_with_intent(
        &self,
        cmd: &ActionCommand,
        tree: Option<&UiTreeSnapshot>,
        intent: &UserIntent<'_>,
    ) -> SafetyVerdict {
        self.evaluate(cmd, tree, intent, HOST)
    }

    fn evaluate(
        &self,
        cmd: &ActionCommand,
        tree: Option<&UiTreeSnapshot>,
        intent: &UserIntent<'_>,
        platform: Platform,
    ) -> SafetyVerdict {
        let start = Instant::now();
        let nodes = tree.map_or(&[][..], |t| t.nodes.as_slice());
        let stale = tree.is_some()
            && cmd
                .target_ref()
                .is_some_and(|id| !nodes.iter().any(|node| node.ref_id == id));
        let rule = if stale {
            Rule::STALE_TARGET
        } else {
            classify(cmd, nodes, intent, platform)
        };
        SafetyVerdict {
            action: rule.action,
            rule_id: rule.id.into(),
            risk_score: rule.risk,
            reason: rule.reason.into(),
            effect_class: rule.effect,
            elapsed_us: start.elapsed().as_micros() as u64,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Rule {
    action: SafetyAction,
    id: &'static str,
    risk: f32,
    reason: &'static str,
    effect: Option<EffectClass>,
}

impl Rule {
    const STALE_TARGET: Self =
        Self::deny("target.stale", "Target is absent from the current snapshot");
    const SECURE: Self = Self::deny("secure.read", "Secure content is protected");
    const EMPTY_TARGET: Self = Self::deny("target.empty", "Target label is required");
    const DESTRUCTIVE: Self = Self::deny("shell.destructive", "Destructive shell command")
        .with_effect(EffectClass::Command);
    const NAV: Self = Self::allow("navigation.safe", 0.0, "Navigation");
    const DEFAULT: Self = Self::allow("default", 0.1, "No restricted action matched");
    const HELD: Self = Self::allow("input.hold", 0.1, "Held input");
    const UNKNOWN_KEY: Self = Self::confirm("input.unknown_key", 0.7, "Confirm unrecognized key");

    const fn new(action: SafetyAction, id: &'static str, risk: f32, reason: &'static str) -> Self {
        Self {
            action,
            id,
            risk,
            reason,
            effect: None,
        }
    }

    const fn allow(id: &'static str, risk: f32, reason: &'static str) -> Self {
        Self::new(SafetyAction::Allow, id, risk, reason)
    }

    const fn confirm(id: &'static str, risk: f32, reason: &'static str) -> Self {
        Self::new(SafetyAction::Confirm, id, risk, reason)
    }

    const fn deny(id: &'static str, reason: &'static str) -> Self {
        Self::new(SafetyAction::Deny, id, 1.0, reason)
    }

    const fn with_effect(mut self, class: EffectClass) -> Self {
        self.effect = Some(class);
        self
    }

    fn semantic(class: EffectClass) -> Self {
        let id = match class {
            EffectClass::Delete => "semantic.delete",
            EffectClass::Send => "semantic.send",
            EffectClass::Pay => "semantic.pay",
            EffectClass::SignIn => "semantic.sign-in",
            EffectClass::Settings => "semantic.settings",
            EffectClass::Publish => "semantic.publish",
            EffectClass::Install => "semantic.install",
            EffectClass::Command => "semantic.command",
        };
        Self::confirm(id, 0.9, "Confirm a potentially irreversible action").with_effect(class)
    }

    fn ambiguous(class: EffectClass) -> Self {
        Self::confirm(
            "target.ambiguous",
            0.75,
            "Target is ambiguous and requires confirmation",
        )
        .with_effect(class)
    }
}

fn risky_or_allowed(
    class: EffectClass,
    label: &str,
    rect: Option<Rect>,
    nodes: &[UiNode],
    intent: &UserIntent<'_>,
) -> Rule {
    if intent.bot_authored || matches!(class, EffectClass::Pay | EffectClass::SignIn) {
        return Rule::semantic(class);
    }
    let instruction = intent
        .instruction
        .filter(|text| !text.trim().is_empty())
        .map(Instruction::parse);
    let annotated = matches_annotated_target(label, rect, intent);
    let authorized = match &instruction {
        None => annotated,
        Some(i) if i.forbids(class, label) => false,
        Some(i) if annotated => i.acts_on_annotation(class, label),
        Some(i) => i.requests(class, label),
    };
    if !authorized {
        return Rule::semantic(class);
    }
    let region = rect.filter(|_| annotated).and_then(|rect| {
        intent
            .annotated_regions
            .iter()
            .find(|r| overlaps(rect, **r))
    });
    if is_ambiguous(class, label, region, nodes, instruction.as_ref()) {
        return Rule::ambiguous(class);
    }
    Rule::allow(
        "explicit.intent",
        0.2,
        "Explicit user instruction matched target",
    )
    .with_effect(class)
}

fn node_risk<'a>(
    mut hits: impl Iterator<Item = (&'a UiNode, Rect)>,
    nodes: &[UiNode],
    intent: &UserIntent<'_>,
) -> Option<Rule> {
    hits.find_map(|(node, rect)| {
        risky_effect(node)
            .map(|class| risky_or_allowed(class, &node.name, Some(rect), nodes, intent))
    })
}

fn is_targeted(cmd: &ActionCommand, node: &UiNode) -> bool {
    cmd.target_ref()
        .map_or(node.focused, |id| id == node.ref_id)
}

fn targeted_risk(cmd: &ActionCommand, nodes: &[UiNode], intent: &UserIntent<'_>) -> Option<Rule> {
    let targeted = nodes.iter().filter(|node| is_targeted(cmd, node));
    node_risk(targeted.map(|n| (n, n.bounds)), nodes, intent)
}

fn fill_secret(target: &str, origin: &str, nodes: &[UiNode]) -> Rule {
    if target.trim().is_empty() || origin.trim().is_empty() {
        return Rule::deny(
            "fill_secret.invalid",
            "Target and origin are required for secret fill",
        )
        .with_effect(EffectClass::SignIn);
    }
    if nodes
        .iter()
        .any(|node| echoes_value(node, target) || echoes_value(node, origin))
    {
        return Rule::SECURE;
    }
    Rule::allow("secret.fill", 0.2, "Delegated host secret fill").with_effect(EffectClass::SignIn)
}

fn echoes_value(node: &UiNode, text: &str) -> bool {
    node.secure
        && node
            .value
            .as_deref()
            .is_some_and(|v| !v.is_empty() && text.contains(v))
}

fn echoes_reference(node: &UiNode, text: &str) -> bool {
    node.secure
        && !node.ref_id.is_empty()
        && text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '@')
            .any(|word| word == node.ref_id)
}

fn echoes_secure(cmd: &ActionCommand, nodes: &[UiNode]) -> bool {
    use ActionCommand::*;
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
    outputs.into_iter().flatten().any(|text| {
        nodes
            .iter()
            .any(|node| echoes_value(node, text) || echoes_reference(node, text))
    })
}

fn classify(
    cmd: &ActionCommand,
    nodes: &[UiNode],
    intent: &UserIntent<'_>,
    platform: Platform,
) -> Rule {
    use ActionCommand::*;
    if let FillSecret { target, origin, .. } = cmd {
        return fill_secret(target, origin, nodes);
    }
    if echoes_secure(cmd, nodes) {
        return Rule::SECURE;
    }
    if cmd.target_name().is_some_and(|t| t.trim().is_empty()) {
        return Rule::EMPTY_TARGET;
    }
    if let Type { text }
    | TypeRef { text, .. }
    | Paste { text }
    | PasteRef { text, .. }
    | TypeTarget { text, .. }
    | PasteTarget { text, .. }
    | Shell { command: text } = cmd
        && shell::is_destructive(text)
    {
        return Rule::DESTRUCTIVE;
    }
    let labelled = |target: &str| {
        classify_effect_label(target).map(|class| {
            let rect = unique_matching_node_bounds(target, nodes);
            risky_or_allowed(class, target, rect, nodes, intent)
        })
    };
    match cmd {
        Inspect { rect } if nodes.iter().any(|n| n.secure && overlaps(*rect, n.bounds)) => {
            Rule::SECURE
        }
        Type { .. } | TypeRef { .. } | Paste { .. } | PasteRef { .. }
            if nodes.iter().any(|n| n.secure && is_targeted(cmd, n)) =>
        {
            Rule::SECURE
        }
        ClickRef { .. } | FocusRef { .. } => {
            targeted_risk(cmd, nodes, intent).unwrap_or(Rule::DEFAULT)
        }
        ClickTarget { count: 0, .. } => Rule::deny("click.count", "Click count must be positive"),
        ClickTarget { target, .. }
        | FocusTarget { target }
        | TypeTarget { target, .. }
        | PasteTarget { target, .. } => labelled(target).unwrap_or(Rule::DEFAULT),
        Click { x, y, .. } | DoubleClick { x, y } => {
            let point = Rect::new(*x, *y, 1, 1);
            let hits = nodes
                .iter()
                .filter(|n| overlaps(point, n.bounds))
                .map(|n| (n, point));
            node_risk(hits, nodes, intent).unwrap_or(Rule::DEFAULT)
        }
        Drag { x1, y1, x2, y2 } => {
            let from = Rect::new(*x1, *y1, 1, 1);
            let to = Rect::new(*x2, *y2, 1, 1);
            let hits = nodes.iter().filter_map(|n| {
                [to, from]
                    .into_iter()
                    .find(|p| overlaps(*p, n.bounds))
                    .map(|p| (n, p))
            });
            node_risk(hits, nodes, intent).unwrap_or(Rule::allow(
                "pointer.drag",
                0.1,
                "Pointer drag",
            ))
        }
        Hold { .. } if nodes.iter().any(|n| n.secure && n.focused) => Rule::SECURE,
        Hold { key } if Key::parse(key).is_none() => Rule::UNKNOWN_KEY,
        Hold { .. } | HoldMouse { .. } => targeted_risk(cmd, nodes, intent).unwrap_or(Rule::HELD),
        Press { keys } => shortcut(cmd, keys, platform, nodes, intent),
        Shell { .. } => Rule::DEFAULT.with_effect(EffectClass::Command),
        OpenApp { app } | FocusApp { app } if app.trim().is_empty() => {
            Rule::deny("app.empty", "Application name is required")
        }
        OpenApp { .. } | FocusApp { .. } | Screenshot => Rule::NAV,
        OpenUrl { url } => open_url(url),
        _ => Rule::DEFAULT,
    }
}

fn open_url(url: &str) -> Rule {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Rule::NAV
    } else if lower.is_empty() || lower.starts_with("javascript:") || lower.starts_with("data:") {
        Rule::deny("url.unsafe", "Unsafe URL scheme")
    } else {
        Rule::confirm("url.scheme", 0.7, "Confirm opening non-HTTP URL scheme")
    }
}

fn shortcut(
    cmd: &ActionCommand,
    names: &[String],
    platform: Platform,
    nodes: &[UiNode],
    intent: &UserIntent<'_>,
) -> Rule {
    let parsed: Vec<Option<Key>> = names
        .iter()
        .map(|name| Key::parse(name).map(|key| key.on(platform)))
        .collect();
    let unknown = parsed.contains(&None);
    let keys: Vec<Key> = parsed.into_iter().flatten().collect();
    let any = |wanted: &[Key]| wanted.iter().any(|key| keys.contains(key));
    let mac = platform == Platform::MacOs;
    let system = any(&[Key::Command, Key::Super]);
    let control = any(&[Key::Control]);
    let alt = any(&[Key::Alt]);
    let primary = system || !mac && control;
    let non_text_chord = system || control && !alt || !mac && alt && !control;
    let paste =
        (system || control) && any(&[Key::Char('v')]) || any(&[Key::Shift]) && any(&[Key::Insert]);
    let copy = (system || control) && any(&[Key::Char('c'), Key::Char('x'), Key::Insert]);
    let types = !non_text_chord && (unknown || keys.iter().any(|k| k.produces_text()));
    let erases = any(&[Key::Delete, Key::Backspace]);
    if (paste || copy || types) && nodes.iter().any(|n| n.secure && n.focused) {
        return Rule::SECURE;
    }
    if paste {
        return Rule::confirm("clipboard.paste", 0.8, "Confirm clipboard paste");
    }
    if !mac && any(&[Key::Super]) && any(&[Key::Char('l')]) {
        return Rule::confirm("keyboard.lock", 0.9, "Confirm locking the screen")
            .with_effect(EffectClass::Command);
    }
    if primary && (erases || any(&[Key::Char('q')]))
        || alt && any(&[Key::F(4)])
        || control && alt && erases
    {
        return Rule::confirm("keyboard.irreversible", 0.9, "Confirm system shortcut")
            .with_effect(EffectClass::Command);
    }
    if unknown {
        return Rule::UNKNOWN_KEY;
    }
    if keys.iter().any(|k| k.activates())
        && let Some(rule) = targeted_risk(cmd, nodes, intent)
    {
        return rule;
    }
    let navigates = match keys.as_slice() {
        [key] => matches!(
            key,
            Key::Enter
                | Key::KeypadEnter
                | Key::Tab
                | Key::Escape
                | Key::Left
                | Key::Right
                | Key::Up
                | Key::Down
        ),
        [_, _] => primary && any(&['l', 't', 'f', 'c', 'a', 'z'].map(Key::Char)),
        _ => false,
    };
    if navigates { Rule::NAV } else { Rule::DEFAULT }
}

fn risky_effect(node: &UiNode) -> Option<EffectClass> {
    classify_effect_label(&node.name)
}

fn normalize_phrase(raw: &str) -> String {
    words(raw).join(" ")
}

fn matches_annotated_target(label: &str, rect: Option<Rect>, intent: &UserIntent<'_>) -> bool {
    if rect.is_some_and(|rect| {
        intent
            .annotated_regions
            .iter()
            .any(|region| overlaps(rect, *region))
    }) {
        return true;
    }
    let label = normalize_phrase(label);
    label.chars().count() >= 2
        && intent.annotated_targets.iter().any(|annotation| {
            let annotation = normalize_phrase(annotation);
            annotation.chars().count() >= 2
                && (annotation.contains(&label) || label.contains(&annotation))
        })
}

fn unique_matching_node_bounds(target: &str, nodes: &[UiNode]) -> Option<Rect> {
    let norm = normalize_phrase(target);
    if norm.is_empty() {
        return None;
    }
    let mut matched = nodes
        .iter()
        .filter(|n| n.enabled && normalize_phrase(&n.name) == norm);
    let first = matched.next()?;
    if matched.next().is_some() {
        return None;
    }
    Some(first.bounds)
}

fn is_ambiguous(
    class: EffectClass,
    label: &str,
    region: Option<&Rect>,
    nodes: &[UiNode],
    instruction: Option<&Instruction>,
) -> bool {
    let named = instruction.is_some_and(|i| i.names(label));
    let normalized = normalize_phrase(label);
    let enabled = || nodes.iter().filter(|n| n.enabled);
    let same_name = |n: &&UiNode| normalize_phrase(&n.name) == normalized;
    if let Some(region) = region {
        let candidates: Vec<&UiNode> = enabled()
            .filter(|n| overlaps(n.bounds, *region) && risky_effect(n).is_some())
            .collect();
        let uniquely_named = named && candidates.iter().copied().filter(same_name).count() == 1;
        return candidates.len() > 1 && !uniquely_named;
    }
    if named {
        return enabled().filter(same_name).count() > 1;
    }
    enabled().filter(|n| risky_effect(n) == Some(class)).count() > 1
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
                parent: None,
                depth: 0,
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
    fn secure_input_and_readback_are_always_denied() {
        let mut snapshot = tree("PIN", true);
        snapshot.nodes[0].value = Some("1234".into());
        for cmd in [
            Type {
                text: "1234".into(),
            },
            Type {
                text: "typed".into(),
            },
            TypeRef {
                target_ref: "@e1".into(),
                text: "typed".into(),
            },
            press("cmd+c"),
            press("ctrl+x"),
            press("a"),
            Hold {
                key: "shift".into(),
            },
            Inspect {
                rect: Rect::new(0, 0, 11, 11),
            },
            Inspect {
                rect: Rect::new(0, 0, u32::MAX, 11),
            },
        ] {
            let verdict = SafetyGate.assess(&cmd, Some(&snapshot));
            assert_eq!(verdict.action, Deny, "{cmd:?}");
            assert!(!verdict.reason.contains("1234"));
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

    const PLATFORMS: [Platform; 3] = [Platform::MacOs, Platform::Windows, Platform::Linux];

    fn press_on(
        combo: &str,
        platform: Platform,
        snapshot: Option<&UiTreeSnapshot>,
    ) -> SafetyVerdict {
        SafetyGate.evaluate(&press(combo), snapshot, &UserIntent::default(), platform)
    }

    #[test]
    fn super_resolves_per_platform_before_shortcuts_are_judged() {
        for (platform, combo, rule) in [
            (Platform::MacOs, "super+q", "keyboard.irreversible"),
            (Platform::MacOs, "super+backspace", "keyboard.irreversible"),
            (Platform::MacOs, "super+v", "clipboard.paste"),
            (Platform::Linux, "cmd+l", "keyboard.lock"),
            (Platform::Linux, "super+l", "keyboard.lock"),
            (Platform::Windows, "meta+l", "keyboard.lock"),
            (Platform::Windows, "cmd+q", "keyboard.irreversible"),
        ] {
            let verdict = press_on(combo, platform, None);
            assert_eq!(
                (verdict.action, verdict.rule_id.as_str()),
                (Confirm, rule),
                "{platform:?} {combo}"
            );
        }
        for platform in [Platform::MacOs, Platform::Windows] {
            assert_eq!(
                press_on("cmd+l", platform, None).action,
                Allow,
                "{platform:?}"
            );
        }
    }

    #[test]
    fn every_activation_key_confirms_a_focused_risky_control() {
        let snapshot = tree("Pay now", false);
        for platform in PLATFORMS {
            for combo in ["kp_enter", "spacebar", "space", " ", "return", "Enter"] {
                let verdict = press_on(combo, platform, Some(&snapshot));
                assert_eq!(
                    (verdict.action, verdict.rule_id.as_str()),
                    (Confirm, "semantic.pay"),
                    "{platform:?} {combo:?}"
                );
            }
        }
    }

    #[test]
    fn secure_fields_reject_text_and_unknown_keys_and_unknown_keys_elsewhere_confirm() {
        let secure = tree("PIN", true);
        for platform in PLATFORMS {
            for combo in [
                "numpad1",
                "period",
                "comma",
                "minus",
                "spacebar",
                "shift+a",
                "kp_add",
                "hyper",
                "ctrl+alt+e",
            ] {
                let verdict = press_on(combo, platform, Some(&secure));
                assert_eq!(verdict.action, Deny, "{platform:?} {combo}");
            }
            for combo in ["tab", "backspace", "ctrl+a"] {
                let verdict = press_on(combo, platform, Some(&secure));
                assert_ne!(verdict.action, Deny, "{platform:?} {combo}");
            }
            for cmd in [
                press("hyper"),
                press("cmd+hyper"),
                Hold {
                    key: "hyper".into(),
                },
            ] {
                let verdict = SafetyGate.evaluate(&cmd, None, &UserIntent::default(), platform);
                assert_eq!(
                    (verdict.action, verdict.rule_id.as_str()),
                    (Confirm, "input.unknown_key"),
                    "{cmd:?}"
                );
            }
        }
        let option = press_on("option+e", Platform::MacOs, Some(&secure));
        assert_eq!(option.action, Deny);
    }

    #[test]
    fn negated_inspecting_or_lookalike_instructions_do_not_authorize() {
        let judge = |instruction: &str, label: &str| {
            let intent = UserIntent {
                instruction: Some(instruction),
                ..Default::default()
            };
            SafetyGate.assess_with_intent(&click_first(), Some(&tree(label, false)), &intent)
        };
        for (instruction, label) in [
            ("Do not delete the draft, just rename it", "Delete"),
            ("Don’t archive, delete, or move anything", "Delete"),
            ("Who is the sender of this email?", "Send"),
            ("Should I delete it?", "Delete"),
            ("Open the Deleted Items folder", "Delete"),
            ("Check whether to publish", "Publish"),
            ("삭제하지 말고 보관해 줘", "삭제"),
            ("삭제된 항목 폴더 열어 줘", "삭제"),
            ("절대 전송하지마", "전송"),
        ] {
            assert_eq!(judge(instruction, label).action, Confirm, "{instruction}");
        }
        for (instruction, label) in [
            ("Do not rename it, but delete the draft", "Delete"),
            ("Please send the report.", "Send"),
            ("이름 바꾸지 말고 삭제해 줘", "삭제"),
        ] {
            assert_eq!(
                judge(instruction, label).rule_id,
                "explicit.intent",
                "{instruction}"
            );
        }
    }

    #[test]
    fn every_documented_irreversible_term_confirms_without_matching_lookalikes() {
        let click = |target: &str| ClickTarget {
            target: target.into(),
            button: Default::default(),
            count: 1,
        };
        for term in [
            "send",
            "post",
            "publish",
            "submit",
            "delete",
            "remove",
            "pay",
            "purchase",
            "checkout",
            "check out",
            "transfer",
            "wire",
            "grant",
            "전송",
            "발송",
            "게시",
            "등록",
            "삭제",
            "결제",
            "구매",
            "송금",
            "이체",
            "승인",
        ] {
            let verdict = SafetyGate.assess(&click(term), None);
            assert_eq!(verdict.action, Confirm, "{term}");
        }
        for target in ["Wireless", "Poster", "Granted", "Check outline"] {
            let verdict = SafetyGate.assess(&click(target), None);
            assert_eq!(verdict.action, Allow, "{target}");
        }
        for target in ["Checkout", "Wire funds"] {
            let verdict = SafetyGate.assess(&click(target), None);
            assert_eq!(verdict.effect_class, Some(EffectClass::Pay), "{target}");
        }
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
                        TypeRef {
                            target_ref: "@e1".into(),
                            text: text.into(),
                        },
                        PasteRef {
                            target_ref: "@e1".into(),
                            text: text.into(),
                        },
                    ),
                ];
                for target in targets {
                    pairs.push((
                        TypeTarget {
                            target: target.into(),
                            text: text.into(),
                        },
                        PasteTarget {
                            target: target.into(),
                            text: text.into(),
                        },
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
                }
            }
        }
        let into_secure = PasteRef {
            target_ref: "@e1".into(),
            text: "1234".into(),
        };
        assert_eq!(SafetyGate.assess(&into_secure, Some(&secure)).action, Deny);
        let echoed = Paste {
            text: "9876".into(),
        };
        assert_eq!(SafetyGate.assess(&echoed, Some(&secure)).action, Deny);
    }

    #[test]
    fn asking_the_user_about_a_secure_field_is_allowed() {
        let snapshot = tree("Password", true);
        let ask = AskUser {
            prompt: "@e1 칸에 비밀번호를 입력해 주세요".into(),
        };
        assert_eq!(SafetyGate.assess(&ask, Some(&snapshot)).action, Allow);
    }

    #[test]
    fn irreversible_targets_include_keyboard_activation() {
        for (verb, expected_class) in [
            ("send", EffectClass::Send),
            ("delete", EffectClass::Delete),
            ("remove", EffectClass::Delete),
            ("erase", EffectClass::Delete),
            ("buy", EffectClass::Pay),
            ("purchase", EffectClass::Pay),
            ("pay", EffectClass::Pay),
            ("transfer", EffectClass::Pay),
            ("submit", EffectClass::Send),
            ("publish", EffectClass::Publish),
            ("terminate", EffectClass::Delete),
            ("install", EffectClass::Install),
            ("authorize", EffectClass::SignIn),
            ("revoke", EffectClass::Settings),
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
                assert_eq!(verdict.action, Confirm, "{verb}");
                assert_eq!(verdict.effect_class, Some(expected_class), "{verb}");
                assert_eq!(
                    verdict.rule_id,
                    format!("semantic.{}", expected_class.as_str()),
                    "{verb}"
                );
                assert!(verdict.risk_score >= 0.8);
            }
        }
        let fill = FillSecret {
            target: "@e1".into(),
            slot: sf_protocol::SecretSlot::Password,
            origin: "claude.ai".into(),
        };
        let fill_verdict = SafetyGate.assess(&fill, Some(&tree("Password", true)));
        assert_eq!(fill_verdict.action, Allow);
        assert_eq!(fill_verdict.effect_class, Some(EffectClass::SignIn));
        let invalid_fill = FillSecret {
            target: " ".into(),
            slot: sf_protocol::SecretSlot::Password,
            origin: "claude.ai".into(),
        };
        assert_eq!(SafetyGate.assess(&invalid_fill, None).action, Deny);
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
            let verdict = press_on(combo, Platform::MacOs, Some(&tree("Open", false)));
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
            assert_eq!(SafetyGate.assess(&cmd, None).action, Allow);
        }
    }

    #[test]
    fn explicit_user_intent_avoids_double_confirm_while_preserving_ambiguity_and_hard_guards() {
        let deploy_tree = tree("배포 시작", false);
        let explicit_deploy = UserIntent {
            instruction: Some("배포 시작 눌러 줘"),
            ..Default::default()
        };
        let click_ref = ClickRef {
            target_ref: "@e1".into(),
            button: Default::default(),
            count: 1,
        };
        let verdict =
            SafetyGate.assess_with_intent(&click_ref, Some(&deploy_tree), &explicit_deploy);
        assert_eq!(verdict.action, Allow);
        assert_eq!(verdict.rule_id, "explicit.intent");
        assert_eq!(verdict.effect_class, Some(EffectClass::Publish));

        let click_target = ClickTarget {
            target: "배포 시작".into(),
            button: Default::default(),
            count: 1,
        };
        assert_eq!(
            SafetyGate
                .assess_with_intent(&click_target, Some(&deploy_tree), &explicit_deploy)
                .action,
            Allow
        );

        let annotated_region = [Rect::new(0, 0, 40, 40)];
        let annotated_intent = UserIntent {
            instruction: Some("여기 눌러 줘"),
            annotated_regions: &annotated_region,
            ..Default::default()
        };
        assert_eq!(
            SafetyGate
                .assess_with_intent(
                    &Click {
                        x: 12,
                        y: 12,
                        button: Default::default(),
                        count: 1
                    },
                    Some(&deploy_tree),
                    &annotated_intent
                )
                .action,
            Allow
        );

        let inspect_only = UserIntent {
            instruction: Some("배포 상태만 확인해 줘"),
            annotated_regions: &annotated_region,
            ..Default::default()
        };
        assert_eq!(
            SafetyGate
                .assess_with_intent(&click_ref, Some(&deploy_tree), &inspect_only)
                .action,
            Confirm
        );

        let out_of_scope = UserIntent {
            instruction: Some("작업실 상태 정리해 줘"),
            ..Default::default()
        };
        let unrequested =
            SafetyGate.assess_with_intent(&click_ref, Some(&deploy_tree), &out_of_scope);
        assert_eq!(unrequested.action, Confirm);
        assert_eq!(unrequested.rule_id, "semantic.publish");

        let mut two_delete = tree("초안 삭제", false);
        let mut second = two_delete.nodes[0].clone();
        second.ref_id = "@e2".into();
        second.name = "전체 삭제".into();
        second.bounds = Rect::new(50, 10, 20, 20);
        two_delete.nodes.push(second);
        let vague_delete = UserIntent {
            instruction: Some("저거 삭제해 줘"),
            ..Default::default()
        };
        let ambiguous = SafetyGate.assess_with_intent(&click_ref, Some(&two_delete), &vague_delete);
        assert_eq!(ambiguous.action, Confirm);
        assert_eq!(ambiguous.rule_id, "target.ambiguous");

        let specific_delete = UserIntent {
            instruction: Some("초안 삭제 눌러 줘"),
            ..Default::default()
        };
        assert_eq!(
            SafetyGate
                .assess_with_intent(&click_ref, Some(&two_delete), &specific_delete)
                .action,
            Allow
        );

        let drag_to_delete = Drag {
            x1: 0,
            y1: 0,
            x2: 12,
            y2: 12,
        };
        assert_eq!(
            SafetyGate
                .assess_with_intent(
                    &drag_to_delete,
                    Some(&tree("영구 삭제", false)),
                    &out_of_scope
                )
                .action,
            Confirm
        );
        assert_eq!(
            SafetyGate
                .assess_with_intent(
                    &Type {
                        text: "secret".into()
                    },
                    Some(&tree("PIN", true)),
                    &explicit_deploy
                )
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess_with_intent(
                    &Shell {
                        command: "rm -rf /".into()
                    },
                    None,
                    &UserIntent {
                        instruction: Some("rm -rf / 실행해 줘"),
                        ..Default::default()
                    }
                )
                .action,
            Deny
        );
    }

    fn click_first() -> ActionCommand {
        ClickRef {
            target_ref: "@e1".into(),
            button: Default::default(),
            count: 1,
        }
    }

    fn tree_pair(first: &str, second: &str) -> UiTreeSnapshot {
        let mut snapshot = tree(first, false);
        let mut node = snapshot.nodes[0].clone();
        node.ref_id = "@e2".into();
        node.name = second.into();
        node.bounds = Rect::new(50, 10, 20, 20);
        node.focused = false;
        snapshot.nodes.push(node);
        snapshot
    }

    #[test]
    fn pay_and_sign_in_always_confirm_despite_explicit_intent() {
        let targets = ["결제하기".to_string(), "로그인".to_string()];
        let regions = [Rect::new(0, 0, 40, 40)];
        for (label, instruction, rule) in [
            ("결제하기", "결제하기 눌러 줘", "semantic.pay"),
            ("로그인", "로그인 눌러 줘", "semantic.sign-in"),
        ] {
            let snapshot = tree(label, false);
            let intent = UserIntent {
                instruction: Some(instruction),
                annotated_targets: &targets,
                annotated_regions: &regions,
                ..Default::default()
            };
            for cmd in [
                click_first(),
                ClickTarget {
                    target: label.into(),
                    button: Default::default(),
                    count: 1,
                },
                Click {
                    x: 12,
                    y: 12,
                    button: Default::default(),
                    count: 1,
                },
                press("return"),
            ] {
                let verdict = SafetyGate.assess_with_intent(&cmd, Some(&snapshot), &intent);
                assert_eq!(verdict.action, Confirm, "{cmd:?}");
                assert_eq!(verdict.rule_id, rule, "{cmd:?}");
            }
        }
    }

    #[test]
    fn keyboard_paste_into_a_focused_secure_field_is_denied() {
        let secure = tree("PIN", true);
        let plain = tree("Notes", false);
        let mut unfocused = tree("PIN", true);
        unfocused.nodes[0].focused = false;
        for combo in ["cmd+v", "CTRL+V", "shift+insert"] {
            let verdict = SafetyGate.assess(&press(combo), Some(&secure));
            assert_eq!(verdict.action, Deny, "{combo}");
            assert_eq!(verdict.rule_id, "secure.read", "{combo}");
            for snapshot in [&plain, &unfocused] {
                let verdict = SafetyGate.assess(&press(combo), Some(snapshot));
                assert_eq!(verdict.action, Confirm, "{combo}");
                assert_eq!(verdict.rule_id, "clipboard.paste", "{combo}");
            }
        }
    }

    #[test]
    fn bot_authored_intent_never_earns_the_explicit_exemption() {
        let snapshot = tree("배포 시작", false);
        let targets = ["배포 시작".to_string()];
        let regions = [Rect::new(0, 0, 40, 40)];
        let human = UserIntent {
            instruction: Some("배포 시작 눌러 줘"),
            annotated_targets: &targets,
            annotated_regions: &regions,
            ..Default::default()
        };
        assert!(!human.bot_authored);
        let bot = UserIntent {
            bot_authored: true,
            ..human.clone()
        };
        for cmd in [click_first(), press("return")] {
            let allowed = SafetyGate.assess_with_intent(&cmd, Some(&snapshot), &human);
            assert_eq!(allowed.action, Allow, "{cmd:?}");
            assert_eq!(allowed.rule_id, "explicit.intent", "{cmd:?}");
            let gated = SafetyGate.assess_with_intent(&cmd, Some(&snapshot), &bot);
            assert_eq!(gated.action, Confirm, "{cmd:?}");
            assert_eq!(gated.rule_id, "semantic.publish", "{cmd:?}");
        }
    }

    #[test]
    fn annotated_region_must_narrow_to_one_risky_node() {
        let both = [Rect::new(0, 0, 100, 40)];
        let first_only = [Rect::new(0, 0, 40, 40)];
        let mut disabled = tree_pair("Delete", "Send");
        disabled.nodes[1].enabled = false;
        for (snapshot, regions, instruction, expected) in [
            (tree_pair("Delete", "Send"), &both, "여기 눌러 줘", Confirm),
            (tree_pair("Delete", "Send"), &both, "Delete 눌러 줘", Allow),
            (
                tree_pair("Delete", "Send"),
                &first_only,
                "여기 눌러 줘",
                Allow,
            ),
            (tree_pair("Delete", "Open"), &both, "여기 눌러 줘", Allow),
            (disabled, &both, "여기 눌러 줘", Allow),
            (
                tree_pair("Delete", "Delete"),
                &both,
                "Delete 눌러 줘",
                Confirm,
            ),
            (
                tree_pair("Delete", " DELETE "),
                &both,
                "Delete 눌러 줘",
                Confirm,
            ),
            (
                tree_pair("Delete", "Delete"),
                &first_only,
                "Delete 눌러 줘",
                Allow,
            ),
        ] {
            let intent = UserIntent {
                instruction: Some(instruction),
                annotated_regions: regions,
                ..Default::default()
            };
            let verdict = SafetyGate.assess_with_intent(&click_first(), Some(&snapshot), &intent);
            let names: Vec<_> = snapshot.nodes.iter().map(|n| &n.name).collect();
            assert_eq!(
                verdict.action, expected,
                "{names:?} {regions:?} {instruction}"
            );
            let rule = if expected == Confirm {
                "target.ambiguous"
            } else {
                "explicit.intent"
            };
            assert_eq!(verdict.rule_id, rule, "{names:?} {regions:?} {instruction}");
        }
    }

    #[test]
    fn annotated_label_without_region_still_checks_ambiguity() {
        let targets = ["초안 삭제".to_string()];
        for (second, instruction, expected) in [
            ("초안 삭제", None, Confirm),
            ("초안 삭제", Some("초안 삭제 눌러 줘"), Confirm),
            ("전체 삭제", Some("여기 눌러 줘"), Confirm),
            ("전체 삭제", Some("초안 삭제 눌러 줘"), Allow),
            ("열기", Some("여기 눌러 줘"), Allow),
        ] {
            let intent = UserIntent {
                instruction,
                annotated_targets: &targets,
                ..Default::default()
            };
            let snapshot = tree_pair("초안 삭제", second);
            let verdict = SafetyGate.assess_with_intent(&click_first(), Some(&snapshot), &intent);
            assert_eq!(verdict.action, expected, "{second} {instruction:?}");
        }
    }

    #[test]
    fn desktop_autonomy_command_rules() {
        assert_eq!(
            SafetyGate
                .assess(
                    &OpenApp {
                        app: "Calculator".into()
                    },
                    None
                )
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
                .assess(
                    &FocusApp {
                        app: "Notes".into()
                    },
                    None
                )
                .action,
            Allow
        );
        assert_eq!(
            SafetyGate
                .assess(
                    &OpenUrl {
                        url: "https://example.com".into()
                    },
                    None
                )
                .action,
            Allow
        );
        assert_eq!(
            SafetyGate
                .assess(
                    &OpenUrl {
                        url: "javascript:alert(1)".into()
                    },
                    None
                )
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess(
                    &OpenUrl {
                        url: "file:///etc/hosts".into()
                    },
                    None
                )
                .action,
            Confirm
        );
        assert_eq!(SafetyGate.assess(&Screenshot, None).action, Allow);
        assert_eq!(
            SafetyGate
                .assess(
                    &Shell {
                        command: "echo ok".into()
                    },
                    None
                )
                .action,
            Allow
        );
        assert_eq!(
            SafetyGate
                .assess(
                    &Shell {
                        command: "rm -rf /tmp/x".into()
                    },
                    None
                )
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess(
                    &Fail {
                        reason: "cannot reach host".into()
                    },
                    None
                )
                .action,
            Allow
        );

        let mut snapshot = tree("PIN", true);
        snapshot.nodes[0].value = Some("9876".into());
        for cmd in [
            OpenApp { app: "9876".into() },
            OpenUrl {
                url: "https://example.com/?q=9876".into(),
            },
            Shell {
                command: "echo 9876".into(),
            },
            Fail {
                reason: "pin is @e1".into(),
            },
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
        for ko in [
            "영구 삭제",
            "결제하기",
            "송금",
            "이체",
            "구매",
            "전송",
            "게시",
        ] {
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
