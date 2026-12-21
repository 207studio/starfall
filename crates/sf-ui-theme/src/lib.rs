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
pub const PEN_HEX: &str = "#606bd4";
pub const PEN_DARK_HEX: &str = "#7b86eb";
pub const PEN_LIGHT_HEX: &str = "#606bd4";
pub const ON_PEN_HEX: &str = "#fdfcf8";
pub const OK_DARK_HEX: &str = "#a8bda0";
pub const OK_LIGHT_HEX: &str = "#2c5a45";
pub const DANGER_DARK_HEX: &str = "#cd7c5c";
pub const DANGER_LIGHT_HEX: &str = "#c2412d";
pub const CODE_MARK_HEX: &str = "#606bd4";
pub const GOLD_INK_LIGHT_HEX: &str = "#7a5a12";
pub const SURFACE_PANEL_DARK_HEX: &str = "#12203af5";
pub const SURFACE_PANEL_LIGHT_HEX: &str = "#f6f3eaf5";
pub const GLASS_FROSTED_DARK_HEX: &str = "#0f1b30b8";
pub const GLASS_FROSTED_LIGHT_HEX: &str = "#fdfcf8c2";
pub const GLASS_SOLID_DARK_HEX: &str = "#0f1b30e6";
pub const GLASS_SOLID_LIGHT_HEX: &str = "#fdfcf8ee";
pub const GLASS_LINE_DARK_ALPHA: f32 = 0.20;
pub const GLASS_LINE_LIGHT_ALPHA: f32 = 0.16;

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
            pen: PEN_DARK_HEX,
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
            pen: PEN_LIGHT_HEX,
            ok: OK_LIGHT_HEX,
            danger: DANGER_LIGHT_HEX,
            code_mark: CODE_MARK_HEX,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassTokens {
    pub frosted: &'static str,
    pub solid: &'static str,
    pub line_ink_alpha: f32,
}

pub const fn glass(dark: bool) -> GlassTokens {
    if dark {
        GlassTokens {
            frosted: GLASS_FROSTED_DARK_HEX,
            solid: GLASS_SOLID_DARK_HEX,
            line_ink_alpha: GLASS_LINE_DARK_ALPHA,
        }
    } else {
        GlassTokens {
            frosted: GLASS_FROSTED_LIGHT_HEX,
            solid: GLASS_SOLID_LIGHT_HEX,
            line_ink_alpha: GLASS_LINE_LIGHT_ALPHA,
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
            PEN_DARK_HEX,
            PEN_LIGHT_HEX,
            ON_PEN_HEX,
            OK_DARK_HEX,
            OK_LIGHT_HEX,
            DANGER_DARK_HEX,
            DANGER_LIGHT_HEX,
            CODE_MARK_HEX,
            SURFACE_PANEL_DARK_HEX,
            SURFACE_PANEL_LIGHT_HEX,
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

    fn slint_source(name: &str) -> String {
        std::fs::read_to_string(Path::new(THEME_SLINT_DIR).join(name)).expect("slint file")
    }

    fn channels(hex: &str) -> [f64; 4] {
        let byte = |index: usize| {
            hex.get(1 + index * 2..3 + index * 2)
                .map_or(255, |pair| u8::from_str_radix(pair, 16).expect("hex pair"))
        };
        [0, 1, 2, 3].map(|index| f64::from(byte(index)) / 255.0)
    }

    fn composite(glass: &str, backdrop: f64) -> [f64; 3] {
        let [r, g, b, a] = channels(glass);
        [r, g, b].map(|value| value * a + backdrop * (1.0 - a))
    }

    fn luminance(rgb: [f64; 3]) -> f64 {
        let [r, g, b] = rgb.map(|value| {
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn contrast(text: &str, surface: [f64; 3]) -> f64 {
        let [r, g, b, _] = channels(text);
        let first = luminance([r, g, b]);
        let second = luminance(surface);
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }

    #[test]
    fn glass_tokens_stay_in_sync_with_theme_slint() {
        let source = slint_source("theme.slint");
        for line in [
            format!(
                "glass-frosted: dark ? {GLASS_FROSTED_DARK_HEX} : {GLASS_FROSTED_LIGHT_HEX};"
            ),
            format!("glass-solid: dark ? {GLASS_SOLID_DARK_HEX} : {GLASS_SOLID_LIGHT_HEX};"),
            format!(
                "glass-line: ink.with-alpha(dark ? {GLASS_LINE_DARK_ALPHA:.2} : {GLASS_LINE_LIGHT_ALPHA:.2});"
            ),
            format!("gold-ink: dark ? {GOLD_HEX} : {GOLD_INK_LIGHT_HEX};"),
        ] {
            assert!(source.contains(&line), "missing `{line}`");
        }
    }

    #[test]
    fn text_on_glass_is_readable_over_any_desktop() {
        for dark in [true, false] {
            let text = palette(dark);
            let surfaces = glass(dark);
            for glass_hex in [surfaces.frosted, surfaces.solid] {
                for backdrop in [0.0, 1.0] {
                    let surface = composite(glass_hex, backdrop);
                    for (color, required) in [(text.ink, 4.5), (text.muted, 3.0)] {
                        let ratio = contrast(color, surface);
                        assert!(
                            ratio >= required,
                            "{color} on {glass_hex} over {backdrop}: {ratio:.2}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bot_face_keeps_the_byeol_geometry() {
        let source = slint_source("icons.slint");
        for fragment in [
            "M46 11A5 5 0 0 1 54 11Q63 37 89 46A5 5 0 0 1 89 54Q63 63 54 89A5 5 0 0 1 46 89Q37 63 11 54A5 5 0 0 1 11 46Q37 37 46 11Z",
            "viewbox-x: 8.02;",
            "viewbox-y: 8.02;",
            "viewbox-width: 83.96;",
            "viewbox-height: 83.96;",
            "(56 - 8.02 + side * 15 / 2)",
            "(50 - 8.02)",
            "root.unit * 6.38;",
            "root.unit * 17.54",
            "#e9c46a",
            "#141622",
        ] {
            assert!(source.contains(fragment), "missing `{fragment}`");
        }
    }

}
