pub const THEME_SLINT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

pub const BG_DARK_HEX: &str = "#0f1b30";
pub const BG_LIGHT_HEX: &str = "#fdfcf8";
pub const SKY_DARK_HEX: &str = "#12203a";
pub const SKY_LIGHT_HEX: &str = "#f6f3ea";
pub const PANEL_DARK_HEX: &str = "#1b2a46";
pub const PANEL_LIGHT_HEX: &str = "#ffffff";
pub const INK_DARK_HEX: &str = "#f4ecd8";
pub const INK_LIGHT_HEX: &str = "#1b1838";
pub const MUTED_DARK_HEX: &str = "#aeb6c8";
pub const MUTED_LIGHT_HEX: &str = "#5b5672";
pub const GOLD_HEX: &str = "#e9c46a";
pub const ON_GOLD_HEX: &str = "#12213a";
pub const PEN_HEX: &str = "#ff4f2b";
pub const OK_DARK_HEX: &str = "#34d399";
pub const OK_LIGHT_HEX: &str = "#2c5a45";
pub const DANGER_DARK_HEX: &str = "#f43f5e";
pub const DANGER_LIGHT_HEX: &str = "#c2412d";
pub const CODE_MARK_HEX: &str = "#606bd4";

pub const CURVE_PANEL_PX: f32 = 22.0;
pub const CURVE_CARD_PX: f32 = 14.0;
pub const CURVE_PILL_PX: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub dark: bool,
    pub bg: &'static str,
    pub sky: &'static str,
    pub panel: &'static str,
    pub ink: &'static str,
    pub muted: &'static str,
    pub gold: &'static str,
    pub on_gold: &'static str,
    pub pen: &'static str,
    pub ok: &'static str,
    pub danger: &'static str,
    pub code_mark: &'static str,
}

pub const fn palette(dark: bool) -> ThemePalette {
    if dark {
        ThemePalette {
            dark: true,
            bg: BG_DARK_HEX,
            sky: SKY_DARK_HEX,
            panel: PANEL_DARK_HEX,
            ink: INK_DARK_HEX,
            muted: MUTED_DARK_HEX,
            gold: GOLD_HEX,
            on_gold: ON_GOLD_HEX,
            pen: PEN_HEX,
            ok: OK_DARK_HEX,
            danger: DANGER_DARK_HEX,
            code_mark: CODE_MARK_HEX,
        }
    } else {
        ThemePalette {
            dark: false,
            bg: BG_LIGHT_HEX,
            sky: SKY_LIGHT_HEX,
            panel: PANEL_LIGHT_HEX,
            ink: INK_LIGHT_HEX,
            muted: MUTED_LIGHT_HEX,
            gold: GOLD_HEX,
            on_gold: ON_GOLD_HEX,
            pen: PEN_HEX,
            ok: OK_LIGHT_HEX,
            danger: DANGER_LIGHT_HEX,
            code_mark: CODE_MARK_HEX,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn theme_slint_stays_in_sync_with_rust_tokens() {
        let theme_path = Path::new(THEME_SLINT_DIR).join("theme.slint");
        let source = std::fs::read_to_string(&theme_path).expect("theme.slint must exist");
        for hex in [
            BG_DARK_HEX,
            BG_LIGHT_HEX,
            SKY_DARK_HEX,
            SKY_LIGHT_HEX,
            PANEL_DARK_HEX,
            PANEL_LIGHT_HEX,
            INK_DARK_HEX,
            INK_LIGHT_HEX,
            MUTED_DARK_HEX,
            MUTED_LIGHT_HEX,
            GOLD_HEX,
            ON_GOLD_HEX,
            PEN_HEX,
            OK_DARK_HEX,
            OK_LIGHT_HEX,
            DANGER_DARK_HEX,
            DANGER_LIGHT_HEX,
            CODE_MARK_HEX,
        ] {
            assert!(
                source.contains(hex),
                "missing token {hex} in {}",
                theme_path.display()
            );
        }
        assert_eq!(palette(true).bg, BG_DARK_HEX);
        assert_eq!(palette(false).bg, BG_LIGHT_HEX);
    }
}
