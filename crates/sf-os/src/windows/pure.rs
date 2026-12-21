use sf_protocol::{Point, UiRole};

pub const WHEEL_NOTCH: i32 = 120;
const PIXELS_PER_NOTCH: i64 = 100;
const MAX_NOTCHES: i64 = 100;
const TEXT_CHUNK_UNITS: usize = 16;

pub mod control_type {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const HYPERLINK: i32 = 50005;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const LIST: i32 = 50008;
    pub const MENU_ITEM: i32 = 50011;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const TAB_ITEM: i32 = 50019;
    pub const TEXT: i32 = 50020;
    pub const TOOL_BAR: i32 = 50021;
    pub const TREE: i32 = 50023;
    pub const TREE_ITEM: i32 = 50024;
    pub const GROUP: i32 = 50026;
    pub const DATA_GRID: i32 = 50028;
    pub const DATA_ITEM: i32 = 50029;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const WINDOW: i32 = 50032;
    pub const PANE: i32 = 50033;
}

pub fn role(control: i32, class_name: &str, read_only: bool) -> UiRole {
    use control_type::*;
    match control {
        WINDOW if class_name == "#32770" => UiRole::Dialog,
        WINDOW => UiRole::Window,
        BUTTON | SPLIT_BUTTON => UiRole::Button,
        EDIT => UiRole::TextField,
        DOCUMENT if read_only => UiRole::Group,
        DOCUMENT => UiRole::TextArea,
        HYPERLINK => UiRole::Link,
        MENU_ITEM => UiRole::MenuItem,
        TAB_ITEM => UiRole::Tab,
        CHECK_BOX => UiRole::CheckBox,
        RADIO_BUTTON => UiRole::RadioButton,
        COMBO_BOX => UiRole::ComboBox,
        LIST | TREE | DATA_GRID => UiRole::List,
        LIST_ITEM | TREE_ITEM | DATA_ITEM => UiRole::ListItem,
        TEXT => UiRole::StaticText,
        IMAGE => UiRole::Image,
        GROUP | PANE => UiRole::Group,
        TOOL_BAR => UiRole::Toolbar,
        _ => UiRole::Unknown,
    }
}

pub fn absolute(pixel: i32, origin: i32, extent: i32) -> i32 {
    let extent = i64::from(extent.max(1));
    let offset = (i64::from(pixel) - i64::from(origin)).clamp(0, extent - 1);
    ((offset * 65536 + extent - 1) / extent) as i32
}

pub fn wheel_steps(pixels: i32) -> Vec<i32> {
    let limit = MAX_NOTCHES * i64::from(WHEEL_NOTCH);
    let mut left =
        (i64::from(pixels) * i64::from(WHEEL_NOTCH) / PIXELS_PER_NOTCH).clamp(-limit, limit) as i32;
    let mut steps = Vec::new();
    while left != 0 {
        let step = left.clamp(-WHEEL_NOTCH, WHEEL_NOTCH);
        steps.push(step);
        left -= step;
    }
    steps
}

pub fn drag_path(from: Point, to: Point) -> Vec<Point> {
    let dx = i64::from(to.x) - i64::from(from.x);
    let dy = i64::from(to.y) - i64::from(from.y);
    let steps = (dx.abs().max(dy.abs()) / 16).clamp(10, 50);
    (1..=steps)
        .map(|i| Point {
            x: (i64::from(from.x) + dx * i / steps) as i32,
            y: (i64::from(from.y) + dy * i / steps) as i32,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stroke {
    Enter,
    Tab,
    Text(String),
}

pub fn typing_strokes(text: &str) -> Vec<Stroke> {
    let mut strokes = Vec::new();
    let mut chunk = String::new();
    let mut units = 0;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let key = match ch {
            '\r' => {
                chars.next_if_eq(&'\n');
                Some(Stroke::Enter)
            }
            '\n' => Some(Stroke::Enter),
            '\t' => Some(Stroke::Tab),
            _ => None,
        };
        if !chunk.is_empty() && (key.is_some() || units + ch.len_utf16() > TEXT_CHUNK_UNITS) {
            strokes.push(Stroke::Text(std::mem::take(&mut chunk)));
            units = 0;
        }
        match key {
            Some(key) => strokes.push(key),
            None => {
                chunk.push(ch);
                units += ch.len_utf16();
            }
        }
    }
    if !chunk.is_empty() {
        strokes.push(Stroke::Text(chunk));
    }
    strokes
}

pub fn unicode_events(text: &str) -> Vec<(u16, bool)> {
    let mut events = Vec::new();
    for ch in text.chars() {
        let mut buffer = [0; 2];
        let units = ch.encode_utf16(&mut buffer);
        events.extend(units.iter().map(|&unit| (unit, true)));
        events.extend(units.iter().map(|&unit| (unit, false)));
    }
    events
}

pub fn clipboard_text(text: &str) -> Vec<u16> {
    text.replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect()
}

pub fn is_copyable_format(format: u32) -> bool {
    const HANDLE_FORMATS: [u32; 8] = [2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E];
    !HANDLE_FORMATS.contains(&format) && !(0x200..=0x3FF).contains(&format)
}

pub fn clipboard_untouched(owned: bool, rendered: bool, written: u32, current: u32) -> bool {
    owned && (rendered || written == current)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub vk: u16,
    pub extended: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyName {
    Virtual(Key),
    Character(char),
}

pub const VK_RETURN: u16 = 0x0D;
pub const VK_TAB: u16 = 0x09;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_SHIFT: u16 = 0x10;

pub fn key_name(name: &str) -> Option<KeyName> {
    let plain = |vk| {
        Some(KeyName::Virtual(Key {
            vk,
            extended: false,
        }))
    };
    let extended = |vk| Some(KeyName::Virtual(Key { vk, extended: true }));
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "cmd" | "command" | "ctrl" | "control" => plain(VK_CONTROL),
        "shift" => plain(VK_SHIFT),
        "alt" | "option" => plain(0x12),
        "meta" | "super" | "win" | "windows" => extended(0x5B),
        "enter" | "return" => plain(VK_RETURN),
        "kp_enter" => extended(VK_RETURN),
        "tab" => plain(VK_TAB),
        "space" | "spacebar" | " " => plain(0x20),
        "backspace" => plain(0x08),
        "delete" | "del" => extended(0x2E),
        "insert" => extended(0x2D),
        "esc" | "escape" => plain(0x1B),
        "left" | "arrowleft" => extended(0x25),
        "up" | "arrowup" => extended(0x26),
        "right" | "arrowright" => extended(0x27),
        "down" | "arrowdown" => extended(0x28),
        "pageup" => extended(0x21),
        "pagedown" => extended(0x22),
        "end" => extended(0x23),
        "home" => extended(0x24),
        "capslock" => plain(0x14),
        "printscreen" => extended(0x2C),
        "menu" | "apps" | "contextmenu" => extended(0x5D),
        "plus" => plain(0xBB),
        "comma" => plain(0xBC),
        "minus" => plain(0xBD),
        "period" => plain(0xBE),
        _ => {
            if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
                return (1..=24).contains(&n).then(|| plain(0x6F + n)).flatten();
            }
            let mut chars = lower.chars();
            let (ch, None) = (chars.next()?, chars.next()) else {
                return None;
            };
            if ch.is_ascii_alphanumeric() {
                plain(ch.to_ascii_uppercase() as u16)
            } else {
                Some(KeyName::Character(ch))
            }
        }
    }
}

pub fn openable_url(url: &str) -> Option<&str> {
    let url = url.trim();
    if url.chars().any(|c| c.is_control() || c == '"') {
        return None;
    }
    let (scheme, rest) = url.split_once(':')?;
    let ok = match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => rest
            .strip_prefix("//")
            .is_some_and(|host| !host.is_empty() && !host.starts_with('/')),
        "mailto" => !rest.is_empty(),
        _ => false,
    };
    ok.then_some(url)
}

pub fn process_name(path: &str) -> &str {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match file
        .len()
        .checked_sub(4)
        .and_then(|at| file.split_at_checked(at))
    {
        Some((stem, extension)) if extension.eq_ignore_ascii_case(".exe") => stem,
        _ => file,
    }
}

pub fn match_rank(needle: &str, pid: u32, owner: &str, title: &str) -> Option<u8> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let (owner, title) = (owner.to_lowercase(), title.to_lowercase());
    if needle.parse() == Ok(pid) || owner == needle || title == needle {
        Some(0)
    } else if owner.contains(&needle) || title.contains(&needle) {
        Some(1)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows_pixel(absolute: i32, extent: i32) -> i64 {
        i64::from(absolute) * i64::from(extent) / 65536
    }

    #[test]
    fn absolute_coordinates_land_on_the_exact_pixel_across_negative_origins() {
        for (origin, extent) in [(0, 1), (0, 1920), (-2560, 6400), (-1080, 2160), (0, 15360)] {
            for offset in 0..extent {
                let value = absolute(origin + offset, origin, extent);
                assert!((0..=65535).contains(&value));
                assert_eq!(windows_pixel(value, extent), i64::from(offset));
            }
        }
        assert_eq!(absolute(-9000, -2560, 6400), 0);
        assert_eq!(windows_pixel(absolute(9000, -2560, 6400), 6400), 6399);
    }

    #[test]
    fn wheel_steps_keep_sign_and_never_exceed_one_notch() {
        assert!(wheel_steps(0).is_empty());
        assert_eq!(wheel_steps(-300), [-120, -120, -120]);
        assert_eq!(wheel_steps(150), [120, 60]);
        assert_eq!(wheel_steps(3), [3]);
        assert_eq!(wheel_steps(i32::MIN).len(), 100);
    }

    #[test]
    fn drags_move_in_small_steps_and_end_on_the_target() {
        let path = drag_path(Point { x: -100, y: 40 }, Point { x: 700, y: -360 });
        assert_eq!(path.len(), 50);
        assert_eq!(path.last(), Some(&Point { x: 700, y: -360 }));
        assert_eq!(path[0], Point { x: -84, y: 32 });
        assert_eq!(
            drag_path(Point { x: 5, y: 5 }, Point { x: 6, y: 5 }).len(),
            10
        );
    }

    #[test]
    fn typing_turns_line_breaks_and_tabs_into_keys() {
        use Stroke::*;
        assert_eq!(
            typing_strokes("a\r\nb\nc\rd\te"),
            [
                Text("a".into()),
                Enter,
                Text("b".into()),
                Enter,
                Text("c".into()),
                Enter,
                Text("d".into()),
                Tab,
                Text("e".into()),
            ]
        );
    }

    #[test]
    fn typing_chunks_never_split_surrogate_pairs() {
        let text = format!("{}🚀한글", "가".repeat(TEXT_CHUNK_UNITS - 1));
        let strokes = typing_strokes(&text);
        assert_eq!(
            strokes,
            [
                Stroke::Text("가".repeat(TEXT_CHUNK_UNITS - 1)),
                Stroke::Text("🚀한글".into()),
            ]
        );
        assert_eq!(
            unicode_events("🚀a"),
            [
                (0xD83D, true),
                (0xDE80, true),
                (0xD83D, false),
                (0xDE80, false),
                (0x61, true),
                (0x61, false),
            ]
        );
    }

    #[test]
    fn clipboard_text_uses_one_crlf_per_line_and_terminates() {
        let units = clipboard_text("a\nb\r\nc");
        assert_eq!(units.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&units[..units.len() - 1]).unwrap(),
            "a\r\nb\r\nc"
        );
    }

    #[test]
    fn only_memory_backed_clipboard_formats_are_copied() {
        for format in [1, 7, 8, 13, 15, 17, 0xC004] {
            assert!(is_copyable_format(format), "{format}");
        }
        for format in [2, 3, 9, 14, 0x80, 0x82, 0x200, 0x300] {
            assert!(!is_copyable_format(format), "{format}");
        }
    }

    #[test]
    fn clipboard_is_restored_only_when_nobody_else_wrote() {
        assert!(clipboard_untouched(true, false, 7, 7));
        assert!(clipboard_untouched(true, true, 7, 8));
        assert!(!clipboard_untouched(true, false, 7, 8));
        assert!(!clipboard_untouched(false, true, 7, 7));
    }

    #[test]
    fn key_names_cover_modifiers_navigation_and_characters() {
        let vk = |name| match key_name(name) {
            Some(KeyName::Virtual(key)) => Some((key.vk, key.extended)),
            _ => None,
        };
        assert_eq!(vk("CMD"), Some((VK_CONTROL, false)));
        assert_eq!(vk("ctrl"), Some((VK_CONTROL, false)));
        assert_eq!(vk("win"), Some((0x5B, true)));
        assert_eq!(vk("Left"), Some((0x25, true)));
        assert_eq!(vk("delete"), Some((0x2E, true)));
        assert_eq!(vk("backspace"), Some((0x08, false)));
        assert_eq!(vk("f1"), Some((0x70, false)));
        assert_eq!(vk("f24"), Some((0x87, false)));
        assert_eq!(vk("f"), Some((0x46, false)));
        assert_eq!(vk("7"), Some((0x37, false)));
        assert_eq!(key_name("["), Some(KeyName::Character('[')));
        assert_eq!(key_name("f25"), None);
        assert_eq!(key_name("fn"), None);
        assert_eq!(key_name("hyper"), None);
        assert_eq!(key_name(""), None);
    }

    #[test]
    fn only_web_and_mail_urls_open_and_ampersands_survive() {
        for url in [
            "https://example.com/?a=1&b=2|calc",
            "HTTP://EXAMPLE.COM",
            "mailto:someone@example.com?subject=hi",
        ] {
            assert_eq!(openable_url(url), Some(url));
        }
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-settings:",
            "calc.exe",
            "C:\\Windows\\notepad.exe",
            "https:calc",
            "https://",
            "https:///C:/x",
            "https://a.example/\" --flag",
            "https://a.example/\r\nx",
            "mailto:",
        ] {
            assert_eq!(openable_url(url), None, "{url}");
        }
    }

    #[test]
    fn roles_map_to_protocol_roles() {
        use control_type::*;
        assert_eq!(role(EDIT, "Edit", false), UiRole::TextField);
        assert_eq!(role(DOCUMENT, "", false), UiRole::TextArea);
        assert_eq!(role(DOCUMENT, "", true), UiRole::Group);
        assert_eq!(role(WINDOW, "#32770", false), UiRole::Dialog);
        assert_eq!(role(WINDOW, "Notepad", false), UiRole::Window);
        assert_eq!(role(SPLIT_BUTTON, "", false), UiRole::Button);
        assert_eq!(role(TREE_ITEM, "", false), UiRole::ListItem);
        assert_eq!(role(0, "", false), UiRole::Unknown);
    }

    #[test]
    fn process_names_drop_the_directory_and_exe_suffix() {
        assert_eq!(process_name("C:\\Program Files\\A\\Code.EXE"), "Code");
        assert_eq!(process_name("1Password.exe"), "1Password");
        assert_eq!(process_name("System"), "System");
        assert_eq!(process_name("가.exe"), "가");
        assert_eq!(process_name("가나다"), "가나다");
    }

    #[test]
    fn app_matching_prefers_exact_over_partial() {
        assert_eq!(match_rank("chrome", 4, "Chrome", "x"), Some(0));
        assert_eq!(match_rank("4", 4, "Chrome", "x"), Some(0));
        assert_eq!(
            match_rank("visual studio", 4, "Code", "a - Visual Studio Code"),
            Some(1)
        );
        assert_eq!(match_rank("slack", 4, "Code", "x"), None);
        assert_eq!(match_rank("  ", 4, "Code", "x"), None);
    }
}
