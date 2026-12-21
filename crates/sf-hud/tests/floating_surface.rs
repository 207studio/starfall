use sf_hud::placement::{BAR_HEIGHT_PT, BAR_WIDTH_PT};
use sf_hud::state::{HudChatMessage, HudLaunchConfig, StandaloneController};
use sf_hud::{HudWindow, create_hud_window};
use sf_protocol::Rect;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, PlatformError, SharedString};
use std::rc::Rc;
use std::sync::Arc;

const DISPLAY: Rect = Rect::new(0, 0, 1440, 900);
const BADGE: (f32, f32) = (40.0, 28.0);

struct HeadlessPlatform {
    surface: Rc<MinimalSoftwareWindow>,
}

impl Platform for HeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.surface.clone())
    }
}

struct Harness {
    surface: Rc<MinimalSoftwareWindow>,
    hud: HudWindow,
}

impl Harness {
    fn launch() -> Self {
        let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(HeadlessPlatform {
            surface: surface.clone(),
        }))
        .expect("headless platform installs once");
        let config = HudLaunchConfig {
            display_bounds: DISPLAY,
            displays: vec![DISPLAY],
            initial_messages: vec![
                HudChatMessage::assistant("첫 번째 답장"),
                HudChatMessage::assistant("두 번째 답장"),
                HudChatMessage::step("#1 click", "클릭 완료", "ax", true, false),
            ],
            ..HudLaunchConfig::default()
        };
        let (hud, _sender) = create_hud_window(config, Arc::new(StandaloneController))
            .expect("hud window builds headlessly");
        hud.show().expect("hud window shows");
        let harness = Self { surface, hud };
        harness.fit(BAR_WIDTH_PT, BAR_HEIGHT_PT);
        harness
    }

    fn fit(&self, width: u32, height: u32) {
        self.surface.set_size(PhysicalSize::new(width, height));
        slint::platform::update_timers_and_animations();
    }

    fn fit_floating(&self) -> u32 {
        let height = self.hud.get_floating_height().ceil() as u32;
        self.fit(BAR_WIDTH_PT, height);
        height
    }

    fn settle(&self) {
        std::thread::sleep(std::time::Duration::from_millis(400));
        slint::platform::update_timers_and_animations();
    }

    fn press(&self, at: (f32, f32)) {
        let position = LogicalPosition::new(at.0, at.1);
        self.hud
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.hud.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
    }

    fn release(&self, at: (f32, f32)) {
        let position = LogicalPosition::new(at.0, at.1);
        self.hud
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.hud
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
    }

    fn click(&self, at: (f32, f32)) {
        self.press(at);
        self.release(at);
        slint::platform::update_timers_and_animations();
    }

    fn drag(&self, from: (f32, f32), to: (f32, f32)) {
        self.press(from);
        self.release(to);
        slint::platform::update_timers_and_animations();
    }

    fn key(&self, text: impl Into<SharedString>) {
        let text = text.into();
        self.hud
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.hud
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        slint::platform::update_timers_and_animations();
    }

    fn alpha_map(&self) -> AlphaMap {
        let size = self.hud.window().size();
        let mut pixels =
            vec![PremultipliedRgbaColor::default(); (size.width * size.height) as usize];
        self.surface.request_redraw();
        self.surface.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, size.width as usize);
        });
        AlphaMap {
            width: size.width,
            pixels,
        }
    }
}

struct AlphaMap {
    width: u32,
    pixels: Vec<PremultipliedRgbaColor>,
}

impl AlphaMap {
    fn at(&self, x: u32, y: u32) -> u8 {
        self.pixels[(y * self.width + x) as usize].alpha
    }

    fn row_is_clear(&self, y: u32) -> bool {
        (0..self.width).all(|x| self.at(x, y) == 0)
    }
}

fn assert_capsule_floats_on_transparency(map: &AlphaMap) {
    let right = BAR_WIDTH_PT - 1;
    let bottom = BAR_HEIGHT_PT - 1;
    for (x, y) in [(0, 0), (right, 0), (0, bottom), (right, bottom)] {
        assert_eq!(map.at(x, y), 0, "corner ({x},{y}) must stay transparent");
    }
    let glass = map.at(BAR_WIDTH_PT / 2, 4);
    assert!(glass > 0 && glass < 255, "bar must be glass, alpha {glass}");
}

#[test]
fn floating_bar_expands_bubbles_and_annotates_the_whole_display() {
    let harness = Harness::launch();
    harness.settle();

    assert_eq!(harness.hud.get_bubble_count(), 3);
    assert_eq!(harness.fit_floating(), BAR_HEIGHT_PT);
    assert_capsule_floats_on_transparency(&harness.alpha_map());

    harness.click(BADGE);
    let expanded = harness.fit_floating();
    assert!(expanded > BAR_HEIGHT_PT * 3, "expanded to {expanded}");
    harness.settle();
    let map = harness.alpha_map();
    assert_capsule_floats_on_transparency(&map);
    assert!(
        map.row_is_clear(BAR_HEIGHT_PT + 1),
        "the gap below the bar must show the desktop"
    );
    assert_eq!(map.at(BAR_WIDTH_PT - 1, expanded / 2), 0);

    harness.click(BADGE);
    assert_eq!(harness.fit_floating(), BAR_HEIGHT_PT);

    harness.hud.invoke_open_annotate();
    assert!(harness.hud.get_annotate_open());
    harness.fit(DISPLAY.w, DISPLAY.h);
    harness.settle();
    assert_eq!(harness.hud.get_display_width(), DISPLAY.w as f32);
    assert_eq!(harness.hud.get_display_height(), DISPLAY.h as f32);

    harness.click((3.0, 3.0));
    harness.drag((600.0, 300.0), (900.0, 500.0));
    let marks = harness.hud.get_annotate_marks();
    assert_eq!(marks.row_count(), 2);
    let point = marks.row_data(0).expect("point mark");
    assert!(!point.is_region);
    assert!((point.x * DISPLAY.w as f32 - 3.0).abs() < 0.5);
    let region = marks.row_data(1).expect("region mark");
    assert!(region.is_region);
    assert!((region.x * DISPLAY.w as f32 - 600.0).abs() < 0.5);
    assert!((region.w * DISPLAY.w as f32 - 300.0).abs() < 0.5);

    harness.key(slint::platform::Key::Escape);
    assert!(harness.hud.get_annotate_confirm_close());
    harness.key(slint::platform::Key::Escape);
    assert!(!harness.hud.get_annotate_confirm_close());
    assert!(harness.hud.get_annotate_open());

    harness.hud.invoke_annotate_send();
    assert!(!harness.hud.get_annotate_open());
    assert!(harness.hud.get_is_running());
}
