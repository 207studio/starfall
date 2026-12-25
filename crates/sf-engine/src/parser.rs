use sf_protocol::{ActionCommand, MouseButton, Rect, SecretSlot};

#[derive(Debug, Default)]
pub struct LineCommandParser {
    pending: String,
}

impl LineCommandParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &str) -> Vec<ActionCommand> {
        let mut commands = Vec::new();
        for part in chunk.split_inclusive('\n') {
            self.pending.push_str(part);
            if part.ends_with('\n') {
                commands.extend(parse_line(&self.pending));
                self.pending.clear();
            }
        }
        commands
    }

    pub fn finish(&mut self) -> Vec<ActionCommand> {
        let cmd = parse_line(&self.pending);
        self.pending.clear();
        cmd.into_iter().collect()
    }
}

fn clean(line: &str) -> &str {
    let mut s = line.trim();
    loop {
        let prev = s;
        if let Some(inner) = s.strip_prefix("**").and_then(|v| v.strip_suffix("**")) {
            s = inner.trim();
        } else if let Some(rest) = s.strip_prefix(['-', '*', '+', '•']) {
            if rest.starts_with(char::is_whitespace) {
                s = rest.trim_start();
            }
        } else if s.starts_with(|c: char| c.is_ascii_digit()) {
            let rest = s.trim_start_matches(|c: char| c.is_ascii_digit());
            if let Some(body) = rest.strip_prefix(['.', ')']) {
                s = body.trim_start();
            }
        } else if s.starts_with('\x60') && s.ends_with('\x60') {
            s = s.trim_matches('\x60').trim();
        }
        if s == prev {
            return s;
        }
    }
}

fn take_quoted(s: &str) -> Option<(String, &str)> {
    if let Some(body) = s.strip_prefix('"') {
        let mut escaped = false;
        for (idx, ch) in body.char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                let end = 1 + idx + 1;
                let parsed = serde_json::from_str(&s[..end]).ok()?;
                return Some((parsed, &s[end..]));
            }
        }
        return None;
    }
    for (left, right) in [('“', '”'), ('‘', '’'), ('\'', '\'')] {
        if let Some(body) = s.strip_prefix(left) {
            let (text, rest) = body.split_once(right)?;
            return Some((text.to_owned(), rest));
        }
    }
    None
}

fn starts_quoted(s: &str) -> bool {
    s.starts_with(['"', '\'', '“', '‘'])
}

fn quoted(s: &str) -> Option<String> {
    if s.starts_with('"') {
        return serde_json::from_str(s).ok();
    }
    for (left, right) in [('“', '”'), ('‘', '’'), ('\'', '\'')] {
        if let Some(text) = s.strip_prefix(left).and_then(|v| v.strip_suffix(right)) {
            return Some(text.to_owned());
        }
    }
    None
}

fn quoted_or_bare(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with(['"', '\'', '“', '‘']) {
        return quoted(trimmed);
    }
    Some(trimmed.to_owned())
}

fn quoted_or_token(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with(['"', '\'', '“', '‘']) {
        return quoted(trimmed);
    }
    (!trimmed.contains(char::is_whitespace)).then(|| trimmed.to_owned())
}

pub(crate) fn valid_ref(s: &str) -> bool {
    s.strip_prefix("@e")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn valid_mark_ref(s: &str) -> bool {
    s.strip_prefix("@m").is_some_and(|id| {
        !id.is_empty()
            && id.bytes().all(|b| b.is_ascii_digit())
            && id.parse::<u32>().is_ok_and(|n| n > 0)
    })
}

fn click_args(args: &[&str]) -> Option<(MouseButton, u8)> {
    let (button, rest) = match args {
        ["left", rest @ ..] => (MouseButton::Left, rest),
        ["right", rest @ ..] => (MouseButton::Right, rest),
        ["middle", rest @ ..] => (MouseButton::Middle, rest),
        rest => (MouseButton::Left, rest),
    };
    let count = match rest {
        [] => 1,
        [n] => n.strip_prefix('x')?.parse().ok()?,
        _ => return None,
    };
    (count > 0).then_some((button, count))
}

fn key_name(key: &str) -> Option<String> {
    let key = key.trim().to_ascii_lowercase();
    (key.chars().count() == 1
        || matches!(
            key.as_str(),
            "cmd"
                | "command"
                | "ctrl"
                | "control"
                | "meta"
                | "shift"
                | "alt"
                | "option"
                | "fn"
                | "super"
                | "win"
                | "space"
                | "enter"
                | "return"
                | "tab"
                | "esc"
                | "escape"
                | "delete"
                | "del"
                | "backspace"
                | "insert"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "left"
                | "right"
                | "up"
                | "down"
                | "arrowup"
                | "arrowdown"
                | "arrowleft"
                | "arrowright"
                | "capslock"
                | "plus"
                | "minus"
                | "equal"
                | "equals"
                | "multiply"
                | "times"
                | "asterisk"
                | "divide"
                | "slash"
                | "backslash"
                | "period"
                | "comma"
                | "clear"
                | "spacebar"
                | "kp_add"
                | "kp_plus"
                | "kp_sub"
                | "kp_minus"
                | "kp_subtract"
                | "kp_mul"
                | "kp_multiply"
                | "kp_div"
                | "kp_divide"
                | "kp_equal"
                | "kp_clear"
                | "kp_enter"
                | "numpad0"
                | "numpad1"
                | "numpad2"
                | "numpad3"
                | "numpad4"
                | "numpad5"
                | "numpad6"
                | "numpad7"
                | "numpad8"
                | "numpad9"
        )
        || key
            .strip_prefix('f')
            .and_then(|s| s.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n)))
    .then_some(key)
}

pub fn parse_line(line: &str) -> Option<ActionCommand> {
    use ActionCommand::*;
    let cleaned = clean(line);
    if cleaned.eq_ignore_ascii_case("screenshot") {
        return Some(Screenshot);
    }
    if cleaned.eq_ignore_ascii_case("release_mouse") {
        return Some(ReleaseMouse);
    }
    if cleaned.eq_ignore_ascii_case("hold_mouse") {
        return Some(HoldMouse {
            button: MouseButton::Left,
        });
    }
    let (verb, rest) = cleaned.split_once(char::is_whitespace)?;
    let rest = rest.trim();
    let verb = verb.to_ascii_lowercase();
    Some(match verb.as_str() {
        "click" if starts_quoted(rest) => {
            let (target, after) = take_quoted(rest)?;
            if target.trim().is_empty()
                || (!after.is_empty() && !after.starts_with(char::is_whitespace))
            {
                return None;
            }
            let args: Vec<_> = after.split_whitespace().collect();
            let (button, count) = click_args(&args)?;
            ClickTarget {
                target,
                button,
                count,
            }
        }
        "focus" if starts_quoted(rest) => {
            let (target, after) = take_quoted(rest)?;
            if !after.is_empty() || target.trim().is_empty() {
                return None;
            }
            FocusTarget { target }
        }
        "type_at" | "paste_at" => {
            let (target, after) = take_quoted(rest)?;
            if target.trim().is_empty() || !after.starts_with(char::is_whitespace) {
                return None;
            }
            let (text, tail) = take_quoted(after.trim_start())?;
            if !tail.is_empty() {
                return None;
            }
            if verb == "paste_at" {
                PasteTarget { target, text }
            } else {
                TypeTarget { target, text }
            }
        }
        "type" | "paste" if rest.starts_with('@') => {
            let (id, text) = rest.split_once(char::is_whitespace)?;
            let text = quoted(text.trim())?;
            let paste = verb == "paste";
            if valid_ref(id) {
                let target_ref = id.into();
                if paste {
                    PasteRef { target_ref, text }
                } else {
                    TypeRef { target_ref, text }
                }
            } else if valid_mark_ref(id) {
                let target = id.into();
                if paste {
                    PasteTarget { target, text }
                } else {
                    TypeTarget { target, text }
                }
            } else {
                return None;
            }
        }
        "type" => Type {
            text: quoted(rest)?,
        },
        "paste" => Paste {
            text: quoted(rest)?,
        },
        "ask_user" => {
            let prompt = quoted(rest)?;
            if prompt.trim().is_empty() {
                return None;
            }
            AskUser { prompt }
        }
        "say" => Say {
            text: quoted(rest)?,
        },
        "note" => Note {
            text: quoted(rest)?,
        },
        "open_app" => OpenApp {
            app: quoted_or_bare(rest)?,
        },
        "focus_app" => FocusApp {
            app: quoted_or_bare(rest)?,
        },
        "open_url" => OpenUrl {
            url: quoted_or_token(rest)?,
        },
        "shell" => Shell {
            command: quoted(rest)?,
        },
        "fill_secret" => {
            let (target, after) = if starts_quoted(rest) {
                let (t, tail) = take_quoted(rest)?;
                if !tail.starts_with(char::is_whitespace) {
                    return None;
                }
                (t, tail.trim_start())
            } else {
                let (t, tail) = rest.split_once(char::is_whitespace)?;
                if !valid_ref(t) && !valid_mark_ref(t) {
                    return None;
                }
                (t.to_owned(), tail.trim_start())
            };
            let (slot_raw, origin_raw) = after.split_once(char::is_whitespace)?;
            let slot = SecretSlot::parse(slot_raw)?;
            let origin = quoted_or_token(origin_raw)?;
            if target.trim().is_empty() || origin.trim().is_empty() {
                return None;
            }
            FillSecret {
                target,
                slot,
                origin,
            }
        }
        "fail" => Fail {
            reason: quoted(rest)?,
        },
        "done" => Done {
            summary: quoted(rest)?,
        },
        "press" => Press {
            keys: rest.split('+').map(key_name).collect::<Option<Vec<_>>>()?,
        },
        "hold" => Hold {
            key: key_name(rest)?,
        },
        "release" => Release {
            key: key_name(rest)?,
        },
        _ => {
            let fields: Vec<_> = rest.split_whitespace().collect();
            match (verb.as_str(), fields.as_slice()) {
                ("click", [id, args @ ..]) if valid_ref(id) => {
                    let (button, count) = click_args(args)?;
                    ClickRef {
                        target_ref: (*id).into(),
                        button,
                        count,
                    }
                }
                ("click", [id, args @ ..]) if valid_mark_ref(id) => {
                    let (button, count) = click_args(args)?;
                    ClickTarget {
                        target: (*id).into(),
                        button,
                        count,
                    }
                }
                ("focus", [id]) if valid_ref(id) => FocusRef {
                    target_ref: (*id).into(),
                },
                ("focus", [id]) if valid_mark_ref(id) => FocusTarget {
                    target: (*id).into(),
                },
                ("click", [x, y, args @ ..]) => {
                    let (button, count) = click_args(args)?;
                    Click {
                        x: x.parse().ok()?,
                        y: y.parse().ok()?,
                        button,
                        count,
                    }
                }
                ("double", [x, y]) => DoubleClick {
                    x: x.parse().ok()?,
                    y: y.parse().ok()?,
                },
                ("move", [x, y]) => Move {
                    x: x.parse().ok()?,
                    y: y.parse().ok()?,
                },
                ("hold_mouse", [button]) => {
                    let (button, _) = click_args(&[*button])?;
                    HoldMouse { button }
                }
                ("drag", [x1, y1, x2, y2]) => Drag {
                    x1: x1.parse().ok()?,
                    y1: y1.parse().ok()?,
                    x2: x2.parse().ok()?,
                    y2: y2.parse().ok()?,
                },
                ("scroll", [x, y, dx, dy]) => Scroll {
                    x: x.parse().ok()?,
                    y: y.parse().ok()?,
                    dx: dx.parse().ok()?,
                    dy: dy.parse().ok()?,
                },
                ("inspect", [x, y, w, h]) => Inspect {
                    rect: Rect::new(
                        x.parse().ok()?,
                        y.parse().ok()?,
                        w.parse().ok()?,
                        h.parse().ok()?,
                    ),
                },
                ("wait", [ms]) => Wait {
                    ms: ms.parse().ok()?,
                },
                _ => return None,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ActionCommand::*;

    #[test]
    fn any_chunk_boundary_preserves_commands_with_unicode_and_escapes() {
        let input = "Here is my plan:\r\n1. \x60click @e1\x60\r\n- type @e2 “안녕”\n• focus @e1\n2) say \"a\\\"b\"\n\x60\x60\x60\ndone ‘ok’";
        let expected = [
            ClickRef {
                target_ref: "@e1".into(),
                button: MouseButton::Left,
                count: 1,
            },
            TypeRef {
                target_ref: "@e2".into(),
                text: "안녕".into(),
            },
            FocusRef {
                target_ref: "@e1".into(),
            },
            Say {
                text: "a\"b".into(),
            },
            Done {
                summary: "ok".into(),
            },
        ];
        for (i, _) in input.char_indices() {
            let mut parser = LineCommandParser::new();
            let mut commands = parser.push(&input[..i]);
            commands.extend(parser.push(&input[i..]));
            commands.extend(parser.finish());
            assert_eq!(commands, expected);
            assert!(parser.finish().is_empty());
        }
    }

    #[test]
    fn coordinates_counts_and_keys_are_typed() {
        let mut p = LineCommandParser::new();
        let commands=p.push("click -4 6 right x2\nclick 1 2 x3\ndouble 7 8\ndrag 1 2 3 4\nscroll 4 5 -1 30\ntype \"Hello there\"\npress CMD + Shift + Delete\nhold alt\nrelease alt\nwait 200\ninspect 1 2 3 4\nnote 'ok'\n");
        assert_eq!(
            commands,
            [
                Click {
                    x: -4,
                    y: 6,
                    button: MouseButton::Right,
                    count: 2
                },
                Click {
                    x: 1,
                    y: 2,
                    button: MouseButton::Left,
                    count: 3
                },
                DoubleClick { x: 7, y: 8 },
                Drag {
                    x1: 1,
                    y1: 2,
                    x2: 3,
                    y2: 4
                },
                Scroll {
                    x: 4,
                    y: 5,
                    dx: -1,
                    dy: 30
                },
                Type {
                    text: "Hello there".into()
                },
                Press {
                    keys: vec!["cmd".into(), "shift".into(), "delete".into()]
                },
                Hold { key: "alt".into() },
                Release { key: "alt".into() },
                Wait { ms: 200 },
                Inspect {
                    rect: Rect::new(1, 2, 3, 4)
                },
                Note { text: "ok".into() }
            ]
        );
    }

    #[test]
    fn ignores_prose_and_malformed_actions_without_partial_dispatch() {
        for s in [
            "click here",
            "press the button",
            "click @e1 and continue",
            "focus @e",
            "wait -1",
            "click 1 2 x0",
            "click 1 2 x256",
            "type @e2 \"x\" more",
            "type text",
            "inspect 1 2 -3 4",
            "say \"unfinished",
            "press cmd++q",
            "hold on",
        ] {
            assert_eq!(parse_line(s), None, "{s}");
        }
    }

    #[test]
    fn desktop_autonomy_and_math_keys_parse() {
        let mut p = LineCommandParser::new();
        let commands = p.push(
            "open_app \"Calculator\"\nfocus_app Safari\nopen_url https://example.com/a\nshell \"echo 42\"\nscreenshot\nmove 12 34\nhold_mouse right\nrelease_mouse\npress kp_multiply\npress plus\nfail \"not installed\"\n",
        );
        assert_eq!(
            commands,
            [
                OpenApp {
                    app: "Calculator".into()
                },
                FocusApp {
                    app: "Safari".into()
                },
                OpenUrl {
                    url: "https://example.com/a".into()
                },
                Shell {
                    command: "echo 42".into()
                },
                Screenshot,
                Move { x: 12, y: 34 },
                HoldMouse {
                    button: MouseButton::Right
                },
                ReleaseMouse,
                Press {
                    keys: vec!["kp_multiply".into()]
                },
                Press {
                    keys: vec!["plus".into()]
                },
                Fail {
                    reason: "not installed".into()
                },
            ]
        );
    }

    #[test]
    fn semantic_target_commands_parse_and_reject_prose() {
        let mut p = LineCommandParser::new();
        let commands = p.push(
            "click \"Save\"\n\
             click \"계산\" right x2\n\
             click \"Say \\\"Hi\\\"\" middle x3\n\
             click \"Submit\" x2\n\
             click “확인”\n\
             focus \"검색창\"\n\
             focus \"Search \\\"All\\\"\"\n\
             type_at \"검색창\" \"스타폴\"\n\
             type_at \"Input \\\"1\\\"\" \"hello \\\"world\\\"\"\n\
             type_at \"Empty Value\" \"\"\n\
             click @e1 right x2\n\
             click 10 20 left x2\n\
             focus @e3\n\
             type @e4 \"hello\"\n\
             type \"hello\"\n",
        );
        assert_eq!(
            commands,
            [
                ClickTarget {
                    target: "Save".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                ClickTarget {
                    target: "계산".into(),
                    button: MouseButton::Right,
                    count: 2,
                },
                ClickTarget {
                    target: "Say \"Hi\"".into(),
                    button: MouseButton::Middle,
                    count: 3,
                },
                ClickTarget {
                    target: "Submit".into(),
                    button: MouseButton::Left,
                    count: 2,
                },
                ClickTarget {
                    target: "확인".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                FocusTarget {
                    target: "검색창".into(),
                },
                FocusTarget {
                    target: "Search \"All\"".into(),
                },
                TypeTarget {
                    target: "검색창".into(),
                    text: "스타폴".into(),
                },
                TypeTarget {
                    target: "Input \"1\"".into(),
                    text: "hello \"world\"".into(),
                },
                TypeTarget {
                    target: "Empty Value".into(),
                    text: "".into(),
                },
                ClickRef {
                    target_ref: "@e1".into(),
                    button: MouseButton::Right,
                    count: 2,
                },
                Click {
                    x: 10,
                    y: 20,
                    button: MouseButton::Left,
                    count: 2,
                },
                FocusRef {
                    target_ref: "@e3".into(),
                },
                TypeRef {
                    target_ref: "@e4".into(),
                    text: "hello".into(),
                },
                Type {
                    text: "hello".into(),
                },
            ]
        );
        assert_eq!(
            parse_line("fill_secret @e3 password \"claude.ai\""),
            Some(FillSecret {
                target: "@e3".into(),
                slot: SecretSlot::Password,
                origin: "claude.ai".into(),
            })
        );
        assert_eq!(
            parse_line("fill_secret \"Verification code\" one_time_code claude.ai"),
            Some(FillSecret {
                target: "Verification code".into(),
                slot: SecretSlot::OneTimeCode,
                origin: "claude.ai".into(),
            })
        );
        assert_eq!(parse_line("fill_secret @e3 bogus claude.ai"), None);
        for malformed in [
            "click here",
            "click Save",
            "click \"\"",
            "click \"   \"",
            "click \"Save\" bogus",
            "click \"Save\" x0",
            "click \"Save\" x256",
            "click \"Save\"right",
            "click \"Save\" \"extra\"",
            "click \"unterminated",
            "focus here",
            "focus Search",
            "focus \"\"",
            "focus \"   \"",
            "focus \"Search\" extra",
            "focus 'a' 'b'",
            "type_at \"\" \"x\"",
            "type_at \"   \" \"x\"",
            "type_at Search \"x\"",
            "type_at \"Search\" bare",
            "type_at \"Search\"\"x\"",
            "type_at \"Search\"",
            "type_at \"Search\" \"x\" extra",
        ] {
            assert_eq!(parse_line(malformed), None, "{malformed}");
        }
    }

    #[test]
    fn paste_grammar_mirrors_type_and_ask_user_needs_a_reason() {
        for (typed, pasted) in [
            ("type \"a\\nb 한글\"", "paste \"a\\nb 한글\""),
            ("type @e3 “안녕”", "paste @e3 “안녕”"),
            ("type @m2 \"x\"", "paste @m2 \"x\""),
            ("type_at \"Label\" \"text\"", "paste_at \"Label\" \"text\""),
        ] {
            let typed = parse_line(typed).unwrap();
            let pasted = parse_line(pasted).unwrap();
            let expected = match typed {
                Type { text } => Paste { text },
                TypeRef { target_ref, text } => PasteRef { target_ref, text },
                TypeTarget { target, text } => PasteTarget { target, text },
                other => panic!("{other:?}"),
            };
            assert_eq!(pasted, expected);
        }
        assert_eq!(
            parse_line("- ask_user \"Gmail 로그인을 끝내 주세요\""),
            Some(AskUser {
                prompt: "Gmail 로그인을 끝내 주세요".into()
            })
        );
        assert_eq!(
            parse_line("fill_secret @e3 password \"claude.ai\""),
            Some(FillSecret {
                target: "@e3".into(),
                slot: SecretSlot::Password,
                origin: "claude.ai".into(),
            })
        );
        assert_eq!(
            parse_line("fill_secret \"Verification code\" one_time_code claude.ai"),
            Some(FillSecret {
                target: "Verification code".into(),
                slot: SecretSlot::OneTimeCode,
                origin: "claude.ai".into(),
            })
        );
        assert_eq!(parse_line("fill_secret @e3 bogus claude.ai"), None);
        for malformed in [
            "paste",
            "paste bare",
            "paste @e \"x\"",
            "paste @x1 \"x\"",
            "paste_at \"\" \"x\"",
            "paste_at \"Search\"",
            "paste_at Search \"x\"",
            "ask_user",
            "ask_user \"  \"",
            "ask_user help me",
        ] {
            assert_eq!(parse_line(malformed), None, "{malformed}");
        }
    }

    #[test]
    fn som_mark_refs_parse_into_semantic_targets_and_reject_invalid() {
        assert!(valid_mark_ref("@m1"));
        assert!(valid_mark_ref("@m12"));
        assert!(!valid_ref("@m1"));
        assert!(!valid_mark_ref("@e1"));
        for bad in [
            "@m",
            "@m0",
            "@m00",
            "@mabc",
            "@m+1",
            "@m-1",
            "@m99999999999",
        ] {
            assert!(!valid_mark_ref(bad), "{bad}");
        }

        let mut p = LineCommandParser::new();
        let commands = p.push(
            "click @m1\n\
             click @m12 right x2\n\
             click @m2 x2\n\
             click @m5 middle\n\
             focus @m4\n\
             type @m3 \"한글\"\n\
             type @m7 “안녕”\n",
        );
        assert_eq!(
            commands,
            [
                ClickTarget {
                    target: "@m1".into(),
                    button: MouseButton::Left,
                    count: 1,
                },
                ClickTarget {
                    target: "@m12".into(),
                    button: MouseButton::Right,
                    count: 2,
                },
                ClickTarget {
                    target: "@m2".into(),
                    button: MouseButton::Left,
                    count: 2,
                },
                ClickTarget {
                    target: "@m5".into(),
                    button: MouseButton::Middle,
                    count: 1,
                },
                FocusTarget {
                    target: "@m4".into(),
                },
                TypeTarget {
                    target: "@m3".into(),
                    text: "한글".into(),
                },
                TypeTarget {
                    target: "@m7".into(),
                    text: "안녕".into(),
                },
            ]
        );

        for invalid in [
            "click @m0",
            "click @m",
            "click @mabc",
            "click @m1 bogus",
            "click @m1 x0",
            "focus @m0",
            "focus @m",
            "focus @mabc",
            "focus @m4 extra",
            "type @m0 \"hi\"",
            "type @m \"hi\"",
            "type @mabc \"hi\"",
            "type @m3 bare",
            "type @m3 \"hi\" extra",
            "type @m3",
        ] {
            assert_eq!(parse_line(invalid), None, "{invalid}");
        }
    }
}
