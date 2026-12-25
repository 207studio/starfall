#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Command,
    Control,
    Shift,
    Alt,
    Super,
    Function,
    Enter,
    KeypadEnter,
    Tab,
    Space,
    Backspace,
    Delete,
    Insert,
    Escape,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Up,
    Down,
    CapsLock,
    PrintScreen,
    Menu,
    Clear,
    F(u8),
    KeypadDigit(u8),
    KeypadAdd,
    KeypadSubtract,
    KeypadMultiply,
    KeypadDivide,
    KeypadEqual,
    Char(char),
}

impl Key {
    pub fn parse(name: &str) -> Option<Self> {
        if name == " " {
            return Some(Self::Space);
        }
        let lower = name.trim().to_ascii_lowercase();
        Some(match lower.as_str() {
            "cmd" | "command" => Self::Command,
            "ctrl" | "control" | "control_l" => Self::Control,
            "shift" | "shift_l" => Self::Shift,
            "alt" | "option" | "alt_l" => Self::Alt,
            "meta" | "super" | "super_l" | "win" | "windows" => Self::Super,
            "fn" => Self::Function,
            "enter" | "return" => Self::Enter,
            "kp_enter" => Self::KeypadEnter,
            "tab" => Self::Tab,
            "space" | "spacebar" => Self::Space,
            "backspace" => Self::Backspace,
            "delete" | "del" => Self::Delete,
            "insert" => Self::Insert,
            "esc" | "escape" => Self::Escape,
            "home" => Self::Home,
            "end" => Self::End,
            "pageup" | "page_up" | "prior" => Self::PageUp,
            "pagedown" | "page_down" | "next" => Self::PageDown,
            "left" | "arrowleft" => Self::Left,
            "right" | "arrowright" => Self::Right,
            "up" | "arrowup" => Self::Up,
            "down" | "arrowdown" => Self::Down,
            "capslock" => Self::CapsLock,
            "printscreen" => Self::PrintScreen,
            "menu" | "apps" | "contextmenu" => Self::Menu,
            "clear" | "kp_clear" => Self::Clear,
            "kp_add" | "kp_plus" => Self::KeypadAdd,
            "kp_sub" | "kp_minus" | "kp_subtract" => Self::KeypadSubtract,
            "×" | "multiply" | "times" | "kp_mul" | "kp_multiply" => Self::KeypadMultiply,
            "÷" | "divide" | "kp_div" | "kp_divide" => Self::KeypadDivide,
            "kp_equal" => Self::KeypadEqual,
            "plus" => Self::Char('+'),
            "minus" => Self::Char('-'),
            "equal" | "equals" => Self::Char('='),
            "asterisk" => Self::Char('*'),
            "comma" => Self::Char(','),
            "period" => Self::Char('.'),
            "slash" => Self::Char('/'),
            "backslash" => Self::Char('\\'),
            other => return Self::parse_numbered(other).or_else(|| Self::parse_char(other)),
        })
    }

    fn parse_numbered(name: &str) -> Option<Self> {
        if let Some(&[digit @ b'0'..=b'9']) = name.strip_prefix("numpad").map(str::as_bytes) {
            return Some(Self::KeypadDigit(digit - b'0'));
        }
        let number = name.strip_prefix('f')?.parse::<u8>().ok()?;
        (1..=24).contains(&number).then_some(Self::F(number))
    }

    fn parse_char(name: &str) -> Option<Self> {
        let mut chars = name.chars();
        match (chars.next(), chars.next()) {
            (Some(only), None) if !only.is_control() => Some(Self::Char(only)),
            _ => None,
        }
    }

    pub const fn on(self, platform: Platform) -> Self {
        match (self, platform) {
            (Self::Command, Platform::Windows) => Self::Control,
            (Self::Command, Platform::Linux) => Self::Super,
            (Self::Super, Platform::MacOs) => Self::Command,
            _ => self,
        }
    }

    pub const fn activates(self) -> bool {
        matches!(self, Self::Enter | Self::KeypadEnter | Self::Space)
    }

    pub const fn produces_text(self) -> bool {
        matches!(
            self,
            Self::Char(_)
                | Self::Space
                | Self::KeypadDigit(_)
                | Self::KeypadAdd
                | Self::KeypadSubtract
                | Self::KeypadMultiply
                | Self::KeypadDivide
                | Self::KeypadEqual
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_backend_alias_parses_to_its_key() {
        let table: &[(&[&str], Key)] = &[
            (&["cmd", "command"], Key::Command),
            (&["ctrl", "control", "control_l"], Key::Control),
            (&["shift", "shift_l"], Key::Shift),
            (&["alt", "option", "alt_l"], Key::Alt),
            (&["meta", "super", "super_l", "win", "windows"], Key::Super),
            (&["fn"], Key::Function),
            (&["enter", "return"], Key::Enter),
            (&["kp_enter"], Key::KeypadEnter),
            (&["tab"], Key::Tab),
            (&["space", "spacebar", " "], Key::Space),
            (&["backspace"], Key::Backspace),
            (&["delete", "del"], Key::Delete),
            (&["insert"], Key::Insert),
            (&["esc", "escape"], Key::Escape),
            (&["home"], Key::Home),
            (&["end"], Key::End),
            (&["pageup", "page_up", "prior"], Key::PageUp),
            (&["pagedown", "page_down", "next"], Key::PageDown),
            (&["left", "arrowleft"], Key::Left),
            (&["right", "arrowright"], Key::Right),
            (&["up", "arrowup"], Key::Up),
            (&["down", "arrowdown"], Key::Down),
            (&["capslock"], Key::CapsLock),
            (&["printscreen"], Key::PrintScreen),
            (&["menu", "apps", "contextmenu"], Key::Menu),
            (&["clear", "kp_clear"], Key::Clear),
            (&["kp_add", "kp_plus"], Key::KeypadAdd),
            (&["kp_sub", "kp_minus", "kp_subtract"], Key::KeypadSubtract),
            (
                &["×", "multiply", "times", "kp_mul", "kp_multiply"],
                Key::KeypadMultiply,
            ),
            (&["÷", "divide", "kp_div", "kp_divide"], Key::KeypadDivide),
            (&["kp_equal"], Key::KeypadEqual),
            (&["+", "plus"], Key::Char('+')),
            (&["-", "minus"], Key::Char('-')),
            (&["=", "equal", "equals"], Key::Char('=')),
            (&["*", "asterisk"], Key::Char('*')),
            (&[",", "comma"], Key::Char(',')),
            (&[".", "period"], Key::Char('.')),
            (&["/", "slash"], Key::Char('/')),
            (&["\\", "backslash"], Key::Char('\\')),
            (&["["], Key::Char('[')),
            (&["]"], Key::Char(']')),
            (&["'"], Key::Char('\'')),
            (&[";"], Key::Char(';')),
            (&["`"], Key::Char('`')),
        ];
        for (aliases, key) in table {
            for alias in *aliases {
                assert_eq!(Key::parse(alias), Some(*key), "{alias:?}");
                assert_eq!(
                    Key::parse(&alias.to_ascii_uppercase()),
                    Some(*key),
                    "{alias:?}"
                );
            }
        }
        for n in 1..=24 {
            assert_eq!(Key::parse(&format!("F{n}")), Some(Key::F(n)));
        }
        for n in 0..=9 {
            assert_eq!(Key::parse(&format!("numpad{n}")), Some(Key::KeypadDigit(n)));
        }
        for c in ('a'..='z').chain('0'..='9').chain(['ㅂ']) {
            assert_eq!(Key::parse(&c.to_string()), Some(Key::Char(c)));
        }
        for unknown in [
            "", "f0", "f25", "numpad10", "numpad", "hyper", "ab", "\u{7}",
        ] {
            assert_eq!(Key::parse(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn command_and_super_resolve_per_platform() {
        use Platform::{Linux, MacOs, Windows};
        for alias in ["cmd", "command"] {
            let key = Key::parse(alias).unwrap();
            assert_eq!(key.on(MacOs), Key::Command);
            assert_eq!(key.on(Windows), Key::Control);
            assert_eq!(key.on(Linux), Key::Super);
        }
        for alias in ["super", "meta", "win"] {
            let key = Key::parse(alias).unwrap();
            assert_eq!(key.on(MacOs), Key::Command);
            assert_eq!(key.on(Windows), Key::Super);
            assert_eq!(key.on(Linux), Key::Super);
        }
        for platform in [MacOs, Windows, Linux] {
            assert_eq!(Key::Control.on(platform), Key::Control);
            assert_eq!(Key::KeypadEnter.on(platform), Key::KeypadEnter);
        }
    }

    #[test]
    fn activation_and_text_keys_are_classified() {
        for key in [Key::Enter, Key::KeypadEnter, Key::Space] {
            assert!(key.activates(), "{key:?}");
        }
        for key in [Key::Tab, Key::Escape, Key::Char('a'), Key::KeypadDigit(1)] {
            assert!(!key.activates(), "{key:?}");
        }
        for key in [
            Key::Char('a'),
            Key::Space,
            Key::KeypadDigit(7),
            Key::KeypadAdd,
            Key::KeypadSubtract,
            Key::KeypadMultiply,
            Key::KeypadDivide,
            Key::KeypadEqual,
        ] {
            assert!(key.produces_text(), "{key:?}");
        }
        for key in [
            Key::Enter,
            Key::KeypadEnter,
            Key::Tab,
            Key::Command,
            Key::Shift,
            Key::Backspace,
            Key::F(5),
            Key::Clear,
        ] {
            assert!(!key.produces_text(), "{key:?}");
        }
    }
}
