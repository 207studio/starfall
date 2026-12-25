use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use i_slint_core::input::{InternalKeyEvent, KeyEventType};
use sf_ui_theme::THEME_SLINT_DIR;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

slint::slint! {
    #[edition = "1.19"]
    import { SfTheme, SfField } from "../ui/theme.slint";
    import { SfGlyph, SfIcon } from "../ui/icons.slint";

    export component Probe inherits Window {
        in-out property <bool> dark <=> SfTheme.dark;
        in-out property <string> hint <=> field.hint;
        in-out property <string> value <=> field.value;
        out property <color> ink: SfTheme.ink;
        out property <color> muted: SfTheme.muted;
        out property <color> glass-frosted: SfTheme.glass-frosted;
        out property <color> glass-solid: SfTheme.glass-solid;

        width: 200px;
        height: 96px;
        background: #000000;
        forward-focus: field;

        field := SfField {
            x: 0px;
            y: 0px;
            width: 120px;
        }

        SfGlyph {
            x: 0px;
            y: 48px;
            size: 48px;
            icon: SfIcon.pencil;
            color: #ff0000;
        }
    }
}

const WIDTH: usize = 200;
const HEIGHT: usize = 96;

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

thread_local! {
    static WINDOW: Rc<MinimalSoftwareWindow> = {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(window.clone()))).expect("platform");
        window
    };
}

fn open() -> (Rc<MinimalSoftwareWindow>, Probe) {
    let window = WINDOW.with(Rc::clone);
    let probe = Probe::new().expect("probe");
    probe.show().expect("show");
    window.set_size(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    (window, probe)
}

fn frame(window: &MinimalSoftwareWindow) -> Vec<Rgb8Pixel> {
    let mut pixels = vec![Rgb8Pixel::default(); WIDTH * HEIGHT];
    window.request_redraw();
    assert!(window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, WIDTH);
    }));
    pixels
}

fn columns(pixels: &[Rgb8Pixel], range: Range<usize>) -> Vec<Rgb8Pixel> {
    pixels
        .chunks(WIDTH)
        .take(36)
        .flat_map(|row| row[range.clone()].iter().copied())
        .collect()
}

fn press(window: &MinimalSoftwareWindow, text: &str) {
    for character in text.chars() {
        let text = slint::SharedString::from(character);
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
}

fn compose(window: &MinimalSoftwareWindow, preedit: &str) {
    window.dispatch_event(WindowEvent::internal(InternalKeyEvent {
        event_type: KeyEventType::UpdateComposition,
        preedit_text: preedit.into(),
        ..Default::default()
    }));
}

#[test]
fn field_hint_yields_to_input_method_composition() {
    let (window, probe) = open();
    let blank = frame(&window);
    probe.set_hint("WWWWWWWW".into());
    assert!(frame(&window) != blank, "an empty field shows its hint");

    compose(&window, "ha");
    assert!(probe.get_value().is_empty());
    let hinted = frame(&window);
    probe.set_hint("".into());
    assert!(frame(&window) == hinted, "the hint overlaps preedit text");
}

#[test]
fn field_clips_long_text_and_follows_the_cursor() {
    let (window, probe) = open();
    let blank = frame(&window);
    press(&window, &"a".repeat(60));
    assert_eq!(probe.get_value().len(), 60);
    let long = frame(&window);
    for outside in [0..12, 108..WIDTH] {
        assert!(
            columns(&long, outside.clone()) == columns(&blank, outside.clone()),
            "text escaped into columns {outside:?}"
        );
    }

    press(&window, "W");
    assert!(
        columns(&frame(&window), 12..108) != columns(&long, 12..108),
        "text typed past the edge stays out of view"
    );
}

#[test]
fn pencil_shade_is_translucent() {
    let (window, _probe) = open();
    let pixels = frame(&window);
    let body = pixels[(48 + 19) * WIDTH + 19];
    let shade = pixels[(48 + 33) * WIDTH + 33];
    assert_eq!(body.r, 255);
    assert!((150..=156).contains(&shade.r), "shade red is {}", shade.r);
}

fn composite(glass: slint::Color, backdrop: f64) -> [f64; 3] {
    let alpha = f64::from(glass.alpha()) / 255.0;
    rgb(glass).map(|value| value * alpha + backdrop * (1.0 - alpha))
}

fn rgb(color: slint::Color) -> [f64; 3] {
    [color.red(), color.green(), color.blue()].map(|value| f64::from(value) / 255.0)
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

fn contrast(text: slint::Color, surface: [f64; 3]) -> f64 {
    let first = luminance(rgb(text));
    let second = luminance(surface);
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

#[test]
fn text_on_glass_is_readable_over_any_desktop() {
    let (_window, probe) = open();
    for dark in [true, false] {
        probe.set_dark(dark);
        for glass in [probe.get_glass_frosted(), probe.get_glass_solid()] {
            for backdrop in [0.0, 1.0] {
                let surface = composite(glass, backdrop);
                for (name, color, required) in [
                    ("ink", probe.get_ink(), 4.5),
                    ("muted", probe.get_muted(), 3.0),
                ] {
                    let ratio = contrast(color, surface);
                    assert!(
                        ratio >= required,
                        "dark={dark} {name} over {backdrop}: {ratio:.2}"
                    );
                }
            }
        }
    }
}

#[test]
fn bot_face_keeps_the_byeol_geometry() {
    let source =
        std::fs::read_to_string(Path::new(THEME_SLINT_DIR).join("icons.slint")).expect("icons");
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
