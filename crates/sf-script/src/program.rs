
use crate::locate::{Locator, parse_locator};
use crate::text::{chars, norm};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward { Left, Right }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Press { loc: Locator, passkey: Option<String>, src: String },
    Set { loc: Locator, text: String, src: String },
    Type { text: String, src: String },
    Key { name: String, command: bool, src: String },
    Choose { option: String, loc: Locator, src: String },
    Scroll { lines: i64, loc: Option<Locator>, src: String },
    Swipe { toward: Toward, loc: Option<Locator>, src: String },
    Wait { ms: u64, src: String },
    Until { gone: bool, loc: Locator, src: String },
    Expect { loc: Locator, want: Option<String>, src: String },
    Read { loc: Locator, src: String },
    Fill { loc: Locator, what: String, place: String, src: String },
    Find { words: String, src: String },
    Outline { loc: Option<Locator>, src: String },
    Enter { src: String },
    Bad { src: String },
}

impl Step {
    pub fn src(&self) -> &str {
        match self {
            Step::Press { src, .. }
            | Step::Set { src, .. }
            | Step::Type { src, .. }
            | Step::Key { src, .. }
            | Step::Choose { src, .. }
            | Step::Scroll { src, .. }
            | Step::Swipe { src, .. }
            | Step::Wait { src, .. }
            | Step::Until { src, .. }
            | Step::Expect { src, .. }
            | Step::Read { src, .. }
            | Step::Fill { src, .. }
            | Step::Find { src, .. }
            | Step::Outline { src, .. }
            | Step::Enter { src }
            | Step::Bad { src } => src,
        }
    }

    pub fn loc(&self) -> Option<&Locator> {
        match self {
            Step::Press { loc, .. } | Step::Set { loc, .. } | Step::Choose { loc, .. } | Step::Until { loc, .. } | Step::Expect { loc, .. } | Step::Read { loc, .. } | Step::Fill { loc, .. } => Some(loc),
            Step::Scroll { loc, .. } | Step::Swipe { loc, .. } | Step::Outline { loc, .. } => loc.as_ref(),
            _ => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Step::Press { .. } => "press",
            Step::Set { .. } => "set",
            Step::Type { .. } => "type",
            Step::Key { .. } => "key",
            Step::Choose { .. } => "choose",
            Step::Scroll { .. } => "scroll",
            Step::Swipe { .. } => "swipe",
            Step::Wait { .. } => "wait",
            Step::Until { gone: false, .. } => "wait for",
            Step::Until { gone: true, .. } => "wait gone",
            Step::Expect { .. } => "expect",
            Step::Read { .. } => "read",
            Step::Fill { .. } => "fill",
            Step::Find { .. } => "find",
            Step::Outline { .. } => "outline",
            Step::Enter { .. } => "wait for new window",
            Step::Bad { .. } => "not a step",
        }
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("step pattern")
}

static ENTER: LazyLock<Regex> = LazyLock::new(|| re(r"^wait\s+for\s+new\s+window$"));
static PRESS: LazyLock<Regex> = LazyLock::new(|| re(r"^press\s+(.+)$"));
static PASSKEY: LazyLock<Regex> = LazyLock::new(|| re(r#"^(.+?)\s+with\s+passkey\s+for\s+"([^"\s]+)"$"#));
static SET: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s)^set\s+(.+?)\s+to\s+"(.*)"$"#));
static TYPE: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s)^type\s+"(.*)"$"#));
static KEY: LazyLock<Regex> = LazyLock::new(|| re(r"^key\s+(cmd\+)?([a-z0-9]+|[^\sa-z0-9])$"));
static CHOOSE: LazyLock<Regex> = LazyLock::new(|| re(r#"^choose\s+"([^"]*)"\s+from\s+(.+)$"#));
static SCROLL: LazyLock<Regex> = LazyLock::new(|| re(r"^scroll\s+(-?\d+)(?:\s+in\s+(.+))?$"));
static SWIPE: LazyLock<Regex> = LazyLock::new(|| re(r"^swipe\s+(?:(left|right)\s+on\s+(.+)|(back))$"));
static WAIT: LazyLock<Regex> = LazyLock::new(|| re(r"^wait\s+(\d+)$"));
static UNTIL: LazyLock<Regex> = LazyLock::new(|| re(r"^wait\s+(for|gone)\s+(.+)$"));
static EXPECT_IS: LazyLock<Regex> = LazyLock::new(|| re(r#"^expect\s+(.+?)\s+(=|is)\s+"?([^"]*)"?$"#));
static EXPECT: LazyLock<Regex> = LazyLock::new(|| re(r"^expect\s+(.+)$"));
static READ: LazyLock<Regex> = LazyLock::new(|| re(r"^read\s+(.+)$"));
static FILL: LazyLock<Regex> = LazyLock::new(|| re(r#"^fill\s+(.+?)\s+with\s+(username|password|code)\s+for\s+"([^"\s]+)"$"#));
static FIND: LazyLock<Regex> = LazyLock::new(|| re(r#"^find\s+"([^"]*)"$"#));
static OUTLINE: LazyLock<Regex> = LazyLock::new(|| re(r"^outline(?:\s+(.+))?$"));

fn breaks(text: &str) -> String {
    text.replace("\\n", "\n")
}

fn number<T: std::str::FromStr + Bounded>(s: &str) -> T {
    s.parse().unwrap_or(T::MAX)
}

trait Bounded {
    const MAX: Self;
}
impl Bounded for u64 {
    const MAX: Self = u64::MAX;
}
impl Bounded for i64 {
    const MAX: Self = i64::MAX;
}

fn signed(s: &str) -> i64 {
    match s.strip_prefix('-') {
        Some(digits) => -number::<i64>(digits),
        None => number::<i64>(s),
    }
}

pub fn parse_program(text: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    for raw in text.split('\n') {
        let s = raw.trim();
        if s.is_empty() || s.starts_with("//") {
            continue;
        }
        let src = s.to_string();
        let need = |text: &str| parse_locator(text);
        let step = if let Some(m) = PRESS.captures(s) {
            match PASSKEY.captures(&m[1]) {
                Some(p) => need(&p[1]).map(|loc| Step::Press { loc, passkey: Some(p[2].to_ascii_lowercase()), src: src.clone() }),
                None => need(&m[1]).map(|loc| Step::Press { loc, passkey: None, src: src.clone() }),
            }
        } else if let Some(m) = SET.captures(s) {
            need(&m[1]).map(|loc| Step::Set { loc, text: breaks(&m[2]), src: src.clone() })
        } else if let Some(m) = TYPE.captures(s) {
            Some(Step::Type { text: breaks(&m[1]), src: src.clone() })
        } else if let Some(m) = KEY.captures(s) {
            Some(Step::Key { name: m[2].to_string(), command: m.get(1).is_some(), src: src.clone() })
        } else if let Some(m) = CHOOSE.captures(s) {
            need(&m[2]).map(|loc| Step::Choose { option: m[1].to_string(), loc, src: src.clone() })
        } else if let Some(m) = SCROLL.captures(s) {
            Some(Step::Scroll { lines: signed(&m[1]), loc: m.get(2).and_then(|l| parse_locator(l.as_str())), src: src.clone() })
        } else if let Some(m) = SWIPE.captures(s) {
            match (m.get(1), m.get(2)) {
                (Some(side), Some(loc)) => need(loc.as_str()).map(|loc| Step::Swipe { toward: if side.as_str() == "left" { Toward::Left } else { Toward::Right }, loc: Some(loc), src: src.clone() }),
                _ => Some(Step::Swipe { toward: Toward::Right, loc: None, src: src.clone() }),
            }
        } else if let Some(m) = WAIT.captures(s) {
            Some(Step::Wait { ms: number::<u64>(&m[1]), src: src.clone() })
        } else if ENTER.is_match(s) {
            Some(Step::Enter { src: src.clone() })
        } else if let Some(m) = UNTIL.captures(s) {
            need(&m[2]).map(|loc| Step::Until { gone: &m[1] == "gone", loc, src: src.clone() })
        } else if let Some(m) = EXPECT_IS.captures(s) {
            need(&m[1]).map(|loc| Step::Expect { loc, want: Some(m[3].to_string()), src: src.clone() })
        } else if let Some(m) = EXPECT.captures(s) {
            need(&m[1]).map(|loc| Step::Expect { loc, want: None, src: src.clone() })
        } else if let Some(m) = FILL.captures(s) {
            need(&m[1]).map(|loc| Step::Fill { loc, what: m[2].to_string(), place: m[3].to_ascii_lowercase(), src: src.clone() })
        } else if let Some(m) = READ.captures(s) {
            need(&m[1]).map(|loc| Step::Read { loc, src: src.clone() })
        } else if let Some(m) = FIND.captures(s) {
            Some(Step::Find { words: m[1].to_string(), src: src.clone() })
        } else {
            OUTLINE.captures(s).map(|m| Step::Outline { loc: m.get(1).and_then(|l| parse_locator(l.as_str())), src: src.clone() })
        };
        steps.push(step.unwrap_or(Step::Bad { src }));
    }
    steps
}

pub fn history_line(step: &Step) -> String {
    match step {
        Step::Bad { src } => format!("not a step: {src}"),
        Step::Set { loc, text, .. } => format!("set {} ({} characters)", loc.text, chars(text)),
        Step::Type { text, .. } => format!("type {} characters", chars(text)),
        other => other.src().to_string(),
    }
}

pub fn log_line(step: &Step) -> String {
    let at = |loc: Option<&Locator>| match loc {
        Some(l) => format!("{} (name {})", l.role.as_deref().unwrap_or("thing"), l.name.as_deref().map(chars).unwrap_or(0)),
        None => String::new(),
    };
    match step {
        Step::Set { loc, text, .. } => format!("set {}, {} characters", at(Some(loc)), chars(text)),
        Step::Type { text, .. } => format!("type {} characters", chars(text)),
        Step::Choose { option, loc, .. } => format!("choose (option {}) from {}", chars(option), at(Some(loc))),
        Step::Until { gone, loc, .. } => format!("wait {} {}", if *gone { "gone" } else { "for" }, at(Some(loc))),
        Step::Expect { loc, .. } => format!("expect {}", at(Some(loc))),
        Step::Find { words, .. } => format!("find ({} words)", norm(words).split(' ').filter(|w| !w.is_empty()).count()),
        Step::Outline { loc, .. } => match loc {
            Some(l) => format!("outline {}", at(Some(l))),
            None => "outline".into(),
        },
        Step::Key { name, command, .. } => format!("key {}{name}", if *command { "cmd+" } else { "" }),
        Step::Scroll { lines, .. } => format!("scroll {lines}"),
        Step::Swipe { toward, loc: Some(l), .. } => format!("swipe {} on {}", if *toward == Toward::Left { "left" } else { "right" }, at(Some(l))),
        Step::Swipe { loc: None, .. } => "swipe back".into(),
        Step::Wait { ms, .. } => format!("wait {ms}"),
        Step::Enter { .. } => "wait for new window".into(),
        Step::Bad { .. } => "not a step".into(),
        Step::Press { loc, passkey: None, .. } => format!("press {}", at(Some(loc))),
        Step::Press { loc, passkey: Some(_), .. } => format!("press {} with a passkey", at(Some(loc))),
        Step::Read { loc, .. } => format!("read {}", at(Some(loc))),
        Step::Fill { loc, what, .. } => format!("fill {what} into {}", at(Some(loc))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_can_carry_a_passkey_for_one_place() {
        let steps = parse_program("press button \"Sign in with a passkey\" with passkey for \"GitHub.com\"\npress button \"Sign in with passkey\"");
        assert!(matches!(&steps[0], Step::Press { loc, passkey: Some(p), .. } if p == "github.com" && loc.name.as_deref() == Some("Sign in with a passkey")), "{steps:?}");
        assert!(matches!(&steps[1], Step::Press { passkey: None, .. }), "{steps:?}");
    }

    #[test]
    fn a_swipe_goes_left_or_right_on_a_thing_or_back_from_the_edge() {
        let steps = parse_program("swipe left on row \"키위\"\nswipe right on button \"A\"\nswipe back\nswipe up on row \"x\"\nswipe left");
        assert!(matches!(&steps[0], Step::Swipe { toward: Toward::Left, loc: Some(l), .. } if l.name.as_deref() == Some("키위") && l.role.as_deref() == Some("row")), "{steps:?}");
        assert!(matches!(&steps[1], Step::Swipe { toward: Toward::Right, loc: Some(_), .. }), "{steps:?}");
        assert!(matches!(&steps[2], Step::Swipe { toward: Toward::Right, loc: None, .. }), "{steps:?}");
        assert!(matches!(&steps[3], Step::Bad { .. }) && matches!(&steps[4], Step::Bad { .. }), "{steps:?}");
        assert_eq!(log_line(&steps[0]), "swipe left on row (name 2)");
        assert_eq!(log_line(&steps[2]), "swipe back");
    }

    #[test]
    fn any_key_parses_with_or_without_cmd() {
        for (line, name, command) in [("key f5", "f5", false), ("key 7", "7", false), ("key -", "-", false), ("key home", "home", false),
            ("key cmd+s", "s", true), ("key cmd+delete", "delete", true), ("key cmd+v", "v", true), ("key cmd+.", ".", true)] {
            assert!(matches!(parse_program(line).as_slice(), [Step::Key { name: n, command: c, .. }] if n == name && *c == command), "{line}");
        }
    }
}
