use sf_protocol::{
    ActionCommand, EffectClass, Rect, SafetyAction, SafetyVerdict, UiNode, UiTreeSnapshot,
};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct UserIntent<'a> {
    pub instruction: Option<&'a str>,
    pub annotated_targets: &'a [String],
    pub annotated_regions: &'a [Rect],
    pub secure_target_ref: Option<&'a str>,
    pub ambiguous_target: bool,
    pub bot_authored: bool,
}

#[derive(Debug, Default)]
pub struct SafetyGate;

impl SafetyGate {
    pub fn new() -> Self {
        Self
    }

    pub fn assess(&self, cmd: &ActionCommand, tree: Option<&UiTreeSnapshot>) -> SafetyVerdict {
        self.evaluate(cmd, tree, &UserIntent::default())
    }

    pub fn assess_with_intent(
        &self,
        cmd: &ActionCommand,
        tree: Option<&UiTreeSnapshot>,
        intent: &UserIntent<'_>,
    ) -> SafetyVerdict {
        self.evaluate(cmd, tree, intent)
    }

    pub fn assess_with_secure_intent(
        &self,
        cmd: &ActionCommand,
        tree: &UiTreeSnapshot,
        user_target: &str,
    ) -> SafetyVerdict {
        let intent = UserIntent {
            secure_target_ref: Some(user_target),
            ..Default::default()
        };
        self.evaluate(cmd, Some(tree), &intent)
    }

    fn evaluate(
        &self,
        cmd: &ActionCommand,
        tree: Option<&UiTreeSnapshot>,
        intent: &UserIntent<'_>,
    ) -> SafetyVerdict {
        let start = Instant::now();
        let nodes = tree.map_or(&[][..], |t| t.nodes.as_slice());
        let (action, rule, risk_score, reason, effect_class) = if tree.is_some()
            && cmd
                .target_ref()
                .is_some_and(|id| !nodes.iter().any(|node| node.ref_id == id))
        {
            (
                SafetyAction::Deny,
                "target.stale",
                1.0,
                "Target is absent from the current snapshot",
                None,
            )
        } else {
            classify(cmd, nodes, intent)
        };
        SafetyVerdict {
            action,
            rule_id: rule.into(),
            risk_score,
            reason: reason.into(),
            effect_class,
            elapsed_us: start.elapsed().as_micros() as u64,
        }
    }
}

type Rule = (
    SafetyAction,
    &'static str,
    f32,
    &'static str,
    Option<EffectClass>,
);
const SECURE: Rule = (
    SafetyAction::Deny,
    "secure.read",
    1.0,
    "Secure content is protected",
    None,
);
const NAV: Rule = (SafetyAction::Allow, "navigation.safe", 0.0, "Navigation", None);

fn risky_rule(class: EffectClass) -> Rule {
    let rule_id = match class {
        EffectClass::Delete => "semantic.delete",
        EffectClass::Send => "semantic.send",
        EffectClass::Pay => "semantic.pay",
        EffectClass::SignIn => "semantic.sign-in",
        EffectClass::Settings => "semantic.settings",
        EffectClass::Publish => "semantic.publish",
        EffectClass::Install => "semantic.install",
        EffectClass::Command => "semantic.command",
    };
    (
        SafetyAction::Confirm,
        rule_id,
        0.9,
        "Confirm a potentially irreversible action",
        Some(class),
    )
}

fn risky_or_allowed(
    class: EffectClass,
    target_label: Option<&str>,
    target_rect: Option<Rect>,
    nodes: &[UiNode],
    intent: &UserIntent<'_>,
) -> Rule {
    if intent.bot_authored || matches!(class, EffectClass::Pay | EffectClass::SignIn) {
        return risky_rule(class);
    }
    if intent.ambiguous_target {
        return (
            SafetyAction::Confirm,
            "target.ambiguous",
            0.75,
            "Target is ambiguous and requires confirmation",
            Some(class),
        );
    }
    let instr = intent
        .instruction
        .map(str::trim)
        .filter(|text| !text.is_empty());
    if instr.is_some_and(is_inspection_only) {
        return risky_rule(class);
    }
    let annotated = matches_annotated_target(target_label, target_rect, intent);
    let authorized = if annotated {
        instr.is_none_or(|text| {
            has_action_verb(text)
                || classify_effect_label(text) == Some(class)
                || target_label.is_some_and(|label| label_mentioned_in_instruction(label, text))
        })
    } else if let Some(text) = instr {
        classify_effect_label(text) == Some(class)
            || (target_label.is_some_and(|label| label_mentioned_in_instruction(label, text))
                && has_action_verb(text))
    } else {
        false
    };
    if !authorized {
        return risky_rule(class);
    }
    if is_ambiguous_risky_target(class, target_label, target_rect, nodes, intent, annotated) {
        return (
            SafetyAction::Confirm,
            "target.ambiguous",
            0.75,
            "Target is ambiguous and requires confirmation",
            Some(class),
        );
    }
    (
        SafetyAction::Allow,
        "explicit.intent",
        0.2,
        "Explicit user instruction matched target",
        Some(class),
    )
}

fn ambiguous_rule(effect: Option<EffectClass>) -> Rule {
    (
        SafetyAction::Confirm,
        "target.ambiguous",
        0.75,
        "Target is ambiguous and requires confirmation",
        effect,
    )
}

fn classify(cmd: &ActionCommand, nodes: &[UiNode], intent: &UserIntent<'_>) -> Rule {
    use ActionCommand::*;
    use SafetyAction::*;
    let targeted = |node: &&UiNode| {
        cmd.target_ref()
            .map_or(node.focused, |id| id == node.ref_id)
    };
    if let FillSecret { target, origin, .. } = cmd {
        if target.trim().is_empty() || origin.trim().is_empty() {
            return (
                Deny,
                "fill_secret.invalid",
                1.0,
                "Target and origin are required for secret fill",
                Some(EffectClass::SignIn),
            );
        }
        for text in [target.as_str(), origin.as_str()] {
            if nodes.iter().filter(|node| node.secure).any(|node| {
                node.value
                    .as_deref()
                    .is_some_and(|v| !v.is_empty() && text.contains(v))
            }) {
                return SECURE;
            }
        }
        return (
            Allow,
            "secret.fill",
            0.2,
            "Delegated host secret fill",
            Some(EffectClass::SignIn),
        );
    }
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
                return (
                    Deny,
                    "shell.destructive",
                    1.0,
                    "Destructive shell command",
                    Some(EffectClass::Command),
                );
            }
            if let Some(node) = nodes.iter().filter(targeted).find(|n| n.secure) {
                if intent.secure_target_ref != Some(&node.ref_id) || placeholder(text) {
                    return SECURE;
                }
                return (
                    Confirm,
                    "secure.type",
                    0.95,
                    "Confirm user-requested secure input",
                    Some(EffectClass::SignIn),
                );
            }
        }
        ClickRef { .. } | FocusRef { .. } => {
            if let Some((node, class)) = nodes
                .iter()
                .filter(targeted)
                .find_map(|n| risky_effect(n).map(|c| (n, c)))
            {
                return risky_or_allowed(class, Some(&node.name), Some(node.bounds), nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
        }
        ClickTarget { target, count, .. } => {
            if target.trim().is_empty() {
                return (Deny, "target.empty", 1.0, "Target label is required", None);
            }
            if *count == 0 {
                return (
                    Deny,
                    "click.count",
                    1.0,
                    "Click count must be positive",
                    None,
                );
            }
            let rect = unique_matching_node_bounds(target, nodes);
            if let Some(class) = classify_effect_label(target) {
                return risky_or_allowed(class, Some(target.as_str()), rect, nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
        }
        FocusTarget { target } => {
            if target.trim().is_empty() {
                return (Deny, "target.empty", 1.0, "Target label is required", None);
            }
            let rect = unique_matching_node_bounds(target, nodes);
            if let Some(class) = classify_effect_label(target) {
                return risky_or_allowed(class, Some(target.as_str()), rect, nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
        }
        TypeTarget { target, text } | PasteTarget { target, text } => {
            if target.trim().is_empty() {
                return (Deny, "target.empty", 1.0, "Target label is required", None);
            }
            if destructive(text) {
                return (
                    Deny,
                    "shell.destructive",
                    1.0,
                    "Destructive shell command",
                    Some(EffectClass::Command),
                );
            }
            let rect = unique_matching_node_bounds(target, nodes);
            if let Some(class) = classify_effect_label(target) {
                return risky_or_allowed(class, Some(target.as_str()), rect, nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
        }
        Click { x, y, .. } | DoubleClick { x, y } => {
            let point = Rect::new(*x, *y, 1, 1);
            if let Some((node, class)) = nodes
                .iter()
                .filter(|n| overlaps(point, n.bounds))
                .find_map(|n| risky_effect(n).map(|c| (n, c)))
            {
                return risky_or_allowed(class, Some(&node.name), Some(point), nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
        }
        Drag { x1, y1, x2, y2 } => {
            let p1 = Rect::new(*x1, *y1, 1, 1);
            let p2 = Rect::new(*x2, *y2, 1, 1);
            if let Some((node, class, hit)) = nodes.iter().find_map(|n| {
                let class = risky_effect(n)?;
                if overlaps(p2, n.bounds) {
                    Some((n, class, p2))
                } else if overlaps(p1, n.bounds) {
                    Some((n, class, p1))
                } else {
                    None
                }
            }) {
                return risky_or_allowed(class, Some(&node.name), Some(hit), nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
            return (Allow, "pointer.drag", 0.1, "Pointer drag", None);
        }
        Hold { .. } => {
            if nodes.iter().any(|n| n.secure && n.focused) {
                return SECURE;
            }
            if let Some((node, class)) = nodes
                .iter()
                .filter(|n| n.focused)
                .find_map(|n| risky_effect(n).map(|c| (n, c)))
            {
                return risky_or_allowed(class, Some(&node.name), Some(node.bounds), nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
            return (Allow, "input.hold", 0.1, "Held input", None);
        }
        HoldMouse { .. } => {
            if let Some((node, class)) = nodes
                .iter()
                .filter(|n| n.focused)
                .find_map(|n| risky_effect(n).map(|c| (n, c)))
            {
                return risky_or_allowed(class, Some(&node.name), Some(node.bounds), nodes, intent);
            }
            if intent.ambiguous_target {
                return ambiguous_rule(None);
            }
            return (Allow, "input.hold", 0.1, "Held input", None);
        }
        Press { keys } => return shortcut(keys, nodes, intent),
        Shell { command } => {
            if destructive(command) {
                return (
                    Deny,
                    "shell.destructive",
                    1.0,
                    "Destructive shell command",
                    Some(EffectClass::Command),
                );
            }
            return (
                Allow,
                "default",
                0.1,
                "No restricted action matched",
                Some(EffectClass::Command),
            );
        }
        OpenApp { app } | FocusApp { app } => {
            if app.trim().is_empty() {
                return (
                    Deny,
                    "app.empty",
                    1.0,
                    "Application name is required",
                    None,
                );
            }
            return NAV;
        }
        OpenUrl { url } => {
            let lower = url.trim().to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                return NAV;
            }
            if lower.is_empty() || lower.starts_with("javascript:") || lower.starts_with("data:") {
                return (Deny, "url.unsafe", 1.0, "Unsafe URL scheme", None);
            }
            return (
                Confirm,
                "url.scheme",
                0.7,
                "Confirm opening non-HTTP URL scheme",
                None,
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
    None,
);

fn locks_the_session(keys: &[String], macos: bool) -> bool {
    let has = |name: &str| keys.iter().any(|k| k.trim().eq_ignore_ascii_case(name));
    !macos && has("l") && ["meta", "super", "win", "windows"].into_iter().any(has)
}

fn shortcut(keys: &[String], nodes: &[UiNode], intent: &UserIntent<'_>) -> Rule {
    let has = |name: &str| keys.iter().any(|k| k.trim().eq_ignore_ascii_case(name));
    let command = has("cmd") || has("command") || has("meta");
    let control = has("ctrl") || has("control");
    let alt = has("alt") || has("option");
    let delete = has("delete") || has("del") || has("backspace");
    let enter = has("return") || has("enter");
    let paste = ((command || control) && has("v")) || (has("shift") && has("insert"));
    let secure = || nodes.iter().any(|n| n.secure && n.focused);
    if (paste || (command || control) && (has("c") || has("x") || has("insert"))) && secure() {
        return SECURE;
    }
    if paste {
        return (
            SafetyAction::Confirm,
            "clipboard.paste",
            0.8,
            "Confirm clipboard paste",
            None,
        );
    }
    if locks_the_session(keys, cfg!(target_os = "macos")) {
        return (
            SafetyAction::Confirm,
            "keyboard.lock",
            0.9,
            "Confirm locking the screen",
            Some(EffectClass::Command),
        );
    }
    if (command && (has("q") || delete)) || (alt && has("f4")) || (control && alt && delete) {
        return (
            SafetyAction::Confirm,
            "keyboard.irreversible",
            0.9,
            "Confirm system shortcut",
            Some(EffectClass::Command),
        );
    }
    if (enter || has("space"))
        && let Some((node, class)) = nodes
            .iter()
            .filter(|n| n.focused)
            .find_map(|n| risky_effect(n).map(|c| (n, c)))
    {
        return risky_or_allowed(class, Some(&node.name), Some(node.bounds), nodes, intent);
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

pub fn classify_effect_label(label: &str) -> Option<EffectClass> {
    let name = label.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["delete", "remove", "erase", "terminate", "삭제"]) {
        return Some(EffectClass::Delete);
    }
    if has(&["buy", "purchase", "pay", "transfer", "결제", "송금", "이체", "구매"]) {
        return Some(EffectClass::Pay);
    }
    if has(&["send", "submit", "전송"]) {
        return Some(EffectClass::Send);
    }
    if has(&["publish", "deploy", "게시", "배포"]) {
        return Some(EffectClass::Publish);
    }
    if has(&["install", "uninstall", "설치"]) {
        return Some(EffectClass::Install);
    }
    if has(&[
        "sign in",
        "sign-in",
        "signin",
        "log in",
        "login",
        "authorize",
        "passkey",
        "로그인",
        "인증",
    ]) {
        return Some(EffectClass::SignIn);
    }
    if has(&["revoke", "permissions", "권한", "설정 변경", "설정 저장"]) {
        return Some(EffectClass::Settings);
    }
    None
}

fn risky_effect(node: &UiNode) -> Option<EffectClass> {
    classify_effect_label(&node.name)
}

fn normalize_phrase(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_inspection_only(instruction: &str) -> bool {
    let lower = instruction.to_ascii_lowercase();
    [
        "누르지 마",
        "클릭하지 마",
        "실행하지 마",
        "바꾸지 마",
        "저장하지 마",
        "삭제하지 마",
        "보내지 마",
        "배포하지 마",
        "상태만",
        "확인만",
        "보기만",
        "조회만",
        "don't click",
        "do not click",
        "don't press",
        "do not press",
        "check only",
        "inspect only",
        "read only",
        "read-only",
        "only check",
        "just check",
        "just look",
        "just inspect",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn has_action_verb(instruction: &str) -> bool {
    let lower = instruction.to_ascii_lowercase();
    [
        "눌러", "누르", "클릭", "탭", "선택", "실행", "진행", "적용", "저장", "보내", "전송",
        "삭제", "지워", "제거", "배포", "게시", "결제", "송금", "이체", "구매", "설치", "로그인",
        "인증", "승인", "허용", "변경", "해 줘", "해줘", "해라", "입력", "click", "press",
        "tap", "select", "run", "execute", "apply", "save", "send", "submit", "delete",
        "remove", "erase", "publish", "deploy", "pay", "buy", "purchase", "transfer",
        "install", "uninstall", "sign in", "signin", "log in", "login", "authorize",
        "confirm", "allow", "change", "type", "paste",
    ]
    .iter()
    .any(|verb| lower.contains(verb))
}

fn label_mentioned_in_instruction(label: &str, instruction: &str) -> bool {
    let norm_label = normalize_phrase(label);
    if norm_label.chars().count() < 2 {
        return false;
    }
    let norm_instr = normalize_phrase(instruction);
    if norm_instr.contains(&norm_label) {
        return true;
    }
    let tokens: Vec<&str> = norm_label
        .split_whitespace()
        .filter(|tok| tok.chars().count() >= 2)
        .collect();
    !tokens.is_empty() && tokens.iter().all(|tok| norm_instr.contains(tok))
}

fn matches_annotated_target(
    target_label: Option<&str>,
    target_rect: Option<Rect>,
    intent: &UserIntent<'_>,
) -> bool {
    if let Some(rect) = target_rect
        && intent
            .annotated_regions
            .iter()
            .any(|region| overlaps(rect, *region))
    {
        return true;
    }
    if let Some(label) = target_label {
        let nl = normalize_phrase(label);
        if nl.chars().count() >= 2
            && intent.annotated_targets.iter().any(|ann| {
                let na = normalize_phrase(ann);
                na.chars().count() >= 2 && (na.contains(&nl) || nl.contains(&na))
            })
        {
            return true;
        }
    }
    false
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

fn is_ambiguous_risky_target(
    class: EffectClass,
    target_label: Option<&str>,
    target_rect: Option<Rect>,
    nodes: &[UiNode],
    intent: &UserIntent<'_>,
    annotated: bool,
) -> bool {
    let instr = intent.instruction.unwrap_or_default();
    if annotated
        && let Some(rect) = target_rect
        && let Some(region) = intent
            .annotated_regions
            .iter()
            .find(|r| overlaps(rect, **r))
    {
        let candidates: Vec<&UiNode> = nodes
            .iter()
            .filter(|n| n.enabled && overlaps(n.bounds, *region) && risky_effect(n).is_some())
            .collect();
        let uniquely_named = target_label.is_some_and(|label| {
            let nl = normalize_phrase(label);
            label_mentioned_in_instruction(label, instr)
                && candidates
                    .iter()
                    .filter(|n| normalize_phrase(&n.name) == nl)
                    .count()
                    == 1
        });
        return candidates.len() > 1 && !uniquely_named;
    }
    if let Some(label) = target_label
        && label_mentioned_in_instruction(label, instr)
    {
        let nl = normalize_phrase(label);
        let same_name = nodes
            .iter()
            .filter(|n| n.enabled && normalize_phrase(&n.name) == nl)
            .count();
        return same_name > 1;
    }
    let same_class = nodes
        .iter()
        .filter(|n| n.enabled && risky_effect(n) == Some(class))
        .count();
    same_class > 1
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
        let verdict = SafetyGate.assess_with_intent(&click_ref, Some(&deploy_tree), &explicit_deploy);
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
                .assess_with_intent(&Click { x: 12, y: 12, button: Default::default(), count: 1 }, Some(&deploy_tree), &annotated_intent)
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
        let unrequested = SafetyGate.assess_with_intent(&click_ref, Some(&deploy_tree), &out_of_scope);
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

        let explicit_ambig = UserIntent {
            instruction: Some("열기 눌러 줘"),
            ambiguous_target: true,
            ..Default::default()
        };
        assert_eq!(
            SafetyGate
                .assess_with_intent(&click_ref, Some(&tree("열기", false)), &explicit_ambig)
                .action,
            Confirm
        );

        let drag_to_delete = Drag { x1: 0, y1: 0, x2: 12, y2: 12 };
        assert_eq!(
            SafetyGate
                .assess_with_intent(&drag_to_delete, Some(&tree("영구 삭제", false)), &out_of_scope)
                .action,
            Confirm
        );
        assert_eq!(
            SafetyGate
                .assess_with_intent(&Type { text: "secret".into() }, Some(&tree("PIN", true)), &explicit_deploy)
                .action,
            Deny
        );
        assert_eq!(
            SafetyGate
                .assess_with_intent(&Shell { command: "rm -rf /".into() }, None, &UserIntent { instruction: Some("rm -rf / 실행해 줘"), ..Default::default() })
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
            for ambiguous_target in [false, true] {
                let intent = UserIntent {
                    instruction: Some(instruction),
                    annotated_targets: &targets,
                    annotated_regions: &regions,
                    ambiguous_target,
                    ..Default::default()
                };
                for cmd in [
                    click_first(),
                    ClickTarget {
                        target: label.into(),
                        button: Default::default(),
                        count: 1,
                    },
                    Click { x: 12, y: 12, button: Default::default(), count: 1 },
                    press("return"),
                ] {
                    let verdict = SafetyGate.assess_with_intent(&cmd, Some(&snapshot), &intent);
                    assert_eq!(verdict.action, Confirm, "{cmd:?}");
                    assert_eq!(verdict.rule_id, rule, "{cmd:?}");
                }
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
            let verdict = SafetyGate.assess_with_secure_intent(&press(combo), &secure, "@e1");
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
        let bot = UserIntent { bot_authored: true, ..human.clone() };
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
            (tree_pair("Delete", "Send"), &first_only, "여기 눌러 줘", Allow),
            (tree_pair("Delete", "Open"), &both, "여기 눌러 줘", Allow),
            (disabled, &both, "여기 눌러 줘", Allow),
            (tree_pair("Delete", "Delete"), &both, "Delete 눌러 줘", Confirm),
            (tree_pair("Delete", " DELETE "), &both, "Delete 눌러 줘", Confirm),
            (tree_pair("Delete", "Delete"), &first_only, "Delete 눌러 줘", Allow),
        ] {
            let intent = UserIntent {
                instruction: Some(instruction),
                annotated_regions: regions,
                ..Default::default()
            };
            let verdict = SafetyGate.assess_with_intent(&click_first(), Some(&snapshot), &intent);
            let names: Vec<_> = snapshot.nodes.iter().map(|n| &n.name).collect();
            assert_eq!(verdict.action, expected, "{names:?} {regions:?} {instruction}");
            let rule = if expected == Confirm { "target.ambiguous" } else { "explicit.intent" };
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
