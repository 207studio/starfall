use sf_hud::annotate::{CORNER_PANEL_EDGE_MARGIN_PX, CORNER_PANEL_WIDTH_PX, panel_height};
use sf_hud::onboarding::{OnboardingPlatform, OnboardingSnapshot};
use sf_hud::placement::{BAR_HEIGHT_PT, BAR_WIDTH_PT, card_origin};
use sf_hud::state::{
    HudAction, HudChatMessage, HudController, HudHandoff, HudLaunchConfig, HudRunPhase, HudState,
    HudUpdate, StandaloneController,
};
use sf_hud::{HudEventSender, HudShield, HudWindow, create_hud_window};
use sf_protocol::{Point, Rect};
use sf_runtime::DispatchShield;
use slint::platform::software_renderer::{
    PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer,
};
use slint::platform::{
    Clipboard, EventLoopProxy, Platform, PointerEventButton, Renderer, WindowAdapter, WindowEvent,
};
use slint::{
    ComponentHandle, EventLoopError, LogicalPosition, Model, PhysicalPosition, PhysicalSize,
    PlatformError, SharedString, WindowPosition, WindowSize,
};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DISPLAY: Rect = Rect::new(0, 0, 1440, 900);
const BADGE: (f32, f32) = (40.0, 28.0);
const BAR_HOME: (i32, i32) = (440, 40);

fn card_home(height: u32) -> (i32, i32) {
    let origin = card_origin(DISPLAY, height);
    (origin.x, origin.y)
}

type Task = Box<dyn FnOnce() + Send>;

static TASKS: Mutex<VecDeque<Task>> = Mutex::new(VecDeque::new());
static CLIPBOARD: Mutex<String> = Mutex::new(String::new());

struct Queue;

impl EventLoopProxy for Queue {
    fn quit_event_loop(&self) -> Result<(), EventLoopError> {
        Ok(())
    }

    fn invoke_from_event_loop(&self, event: Task) -> Result<(), EventLoopError> {
        TASKS.lock().unwrap().push_back(event);
        Ok(())
    }
}

fn pump() {
    loop {
        let task = TASKS.lock().unwrap().pop_front();
        match task {
            Some(task) => task(),
            None => break,
        }
    }
    slint::platform::update_timers_and_animations();
}

struct Surface {
    window: slint::Window,
    renderer: SoftwareRenderer,
    size: Cell<PhysicalSize>,
    position: Cell<PhysicalPosition>,
}

impl WindowAdapter for Surface {
    fn window(&self) -> &slint::Window {
        &self.window
    }

    fn size(&self) -> PhysicalSize {
        self.size.get()
    }

    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }

    fn position(&self) -> Option<PhysicalPosition> {
        Some(self.position.get())
    }

    fn set_position(&self, position: WindowPosition) {
        self.position.set(position.to_physical(1.0));
    }

    fn set_size(&self, size: WindowSize) {
        self.size.set(size.to_physical(1.0));
        self.window.dispatch_event(WindowEvent::Resized {
            size: size.to_logical(1.0),
        });
    }
}

#[derive(Clone, Default)]
struct HeadlessPlatform {
    newest: Rc<RefCell<Option<Rc<Surface>>>>,
}

impl Platform for HeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let surface = Rc::new_cyclic(|adapter: &std::rc::Weak<Surface>| Surface {
            window: slint::Window::new(adapter.clone()),
            renderer: SoftwareRenderer::new_with_repaint_buffer_type(RepaintBufferType::NewBuffer),
            size: Cell::default(),
            position: Cell::default(),
        });
        *self.newest.borrow_mut() = Some(surface.clone());
        Ok(surface)
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Queue))
    }

    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if clipboard == Clipboard::DefaultClipboard {
            *CLIPBOARD.lock().unwrap() = text.to_string();
        }
    }
}

#[derive(Default)]
struct Recorder(Mutex<Vec<HudAction>>);

impl HudController for Recorder {
    fn on_action(&self, action: HudAction, state: &mut HudState) {
        self.0.lock().unwrap().push(action.clone());
        state.apply_local_action(&action);
    }
}

struct Harness {
    surface: Rc<Surface>,
    hud: HudWindow,
    sender: HudEventSender,
}

impl Harness {
    fn launch(
        platform: &HeadlessPlatform,
        controller: Arc<dyn HudController>,
        onboarding: Option<OnboardingSnapshot>,
    ) -> Self {
        let config = HudLaunchConfig {
            display_bounds: DISPLAY,
            displays: vec![DISPLAY],
            initial_messages: vec![
                HudChatMessage::assistant("첫 번째 답장"),
                HudChatMessage::assistant("두 번째 답장"),
                HudChatMessage::step("#1 click", "클릭 완료", "ax", true, false),
            ],
            onboarding,
            ..HudLaunchConfig::default()
        };
        let (hud, sender) =
            create_hud_window(config, controller).expect("hud window builds headlessly");
        hud.show().expect("hud window shows");
        let surface = platform.newest.borrow().clone().expect("surface created");
        let harness = Self {
            surface,
            hud,
            sender,
        };
        harness.fit(BAR_WIDTH_PT, BAR_HEIGHT_PT);
        harness.settle();
        harness
    }

    fn send(&self, update: HudUpdate) {
        self.sender.send(update).expect("update queued");
        pump();
    }

    fn position(&self) -> (i32, i32) {
        let position = self.hud.window().position();
        (position.x, position.y)
    }

    fn fit(&self, width: u32, height: u32) {
        self.surface
            .set_size(WindowSize::Physical(PhysicalSize::new(width, height)));
        slint::platform::update_timers_and_animations();
    }

    fn fit_floating(&self) -> u32 {
        let height = self.hud.get_floating_height().ceil() as u32;
        self.fit(BAR_WIDTH_PT, height);
        height
    }

    fn settle(&self) {
        pump();
        std::thread::sleep(Duration::from_millis(400));
        pump();
    }

    fn press(&self, at: (f32, f32)) {
        let position = LogicalPosition::new(at.0, at.1);
        self.hud
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.hud
            .window()
            .dispatch_event(WindowEvent::PointerPressed {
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
        self.surface
            .renderer
            .render(&mut pixels, size.width as usize);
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

    fn gold_bounds(&self, top: u32, left: u32) -> (u32, u32, u32, u32) {
        let gold = |pixel: &PremultipliedRgbaColor| {
            pixel.alpha == 255
                && pixel.red.abs_diff(0xe9) < 4
                && pixel.green.abs_diff(0xc4) < 4
                && pixel.blue.abs_diff(0x6a) < 4
        };
        let found: Vec<(u32, u32)> = self
            .pixels
            .iter()
            .enumerate()
            .map(|(index, pixel)| (index as u32 % self.width, index as u32 / self.width, pixel))
            .filter(|&(x, y, pixel)| x >= left && y >= top && gold(pixel))
            .map(|(x, y, _)| (x, y))
            .collect();
        let filled = |row: u32| found.iter().filter(|(_, y)| *y == row).count() > 60;
        let found: Vec<(u32, u32)> = found.iter().copied().filter(|&(_, y)| filled(y)).collect();
        let xs = found.iter().map(|(x, _)| *x);
        let ys = found.iter().map(|(_, y)| *y);
        (
            xs.clone().min().expect("a gold button is drawn"),
            ys.clone().min().expect("a gold button is drawn"),
            xs.max().unwrap(),
            ys.max().unwrap(),
        )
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

fn floating_bar_expands_bubbles_and_annotates_the_whole_display(platform: &HeadlessPlatform) {
    let harness = Harness::launch(platform, Arc::new(StandaloneController), None);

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
    let stage_map = harness.alpha_map();
    for (ex, ey) in [(2, DISPLAY.h / 2), (DISPLAY.w / 2, 2)] {
        let p = stage_map.pixels[(ey * stage_map.width + ex) as usize];
        assert!(
            !(p.red > 200 && p.green > 160 && p.blue < 130),
            "annotation stage edge ({ex},{ey}) must not draw a yellow border: {p:?}"
        );
    }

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

    harness.settle();
    let card = harness.alpha_map();
    let column = DISPLAY.w - CORNER_PANEL_EDGE_MARGIN_PX as u32 - CORNER_PANEL_WIDTH_PX as u32 / 2;
    let top = DISPLAY.h
        - CORNER_PANEL_EDGE_MARGIN_PX as u32
        - panel_height(marks.row_count(), false, false) as u32;
    assert!(
        card.at(column, top + 3) > 200,
        "the card reaches its computed top"
    );
    assert!(
        card.at(column, top - 3) < 100,
        "the card stops at its computed top"
    );

    harness.key(slint::platform::Key::Escape);
    assert!(harness.hud.get_annotate_confirm_close());
    harness.settle();
    let confirm_map = harness.alpha_map();
    let card_right = (DISPLAY.w - 16 - 12) as f32;
    let button_top = DISPLAY.h - 16 - 12 - 6 - 32;
    let button_y = (button_top + 16) as f32;
    let mut discard_min_x = u32::MAX;
    let mut discard_max_x = 0u32;
    let mut discard_pixels = 0usize;
    for y in button_top..(button_top + 32) {
        for x in (DISPLAY.w - 320)..DISPLAY.w {
            let p = confirm_map.pixels[(y * confirm_map.width + x) as usize];
            if p.red > p.green + 8 && p.red > p.blue + 12 {
                discard_min_x = discard_min_x.min(x);
                discard_max_x = discard_max_x.max(x);
                discard_pixels += 1;
            }
        }
    }
    assert!(
        discard_pixels >= 80 && discard_max_x > discard_min_x + 40,
        "discard button must render visibly: {discard_pixels} px in {discard_min_x}..{discard_max_x}"
    );
    let discard_x = (discard_min_x + discard_max_x) as f32 / 2.0;

    harness.click((card_right - 24.0, button_y));
    assert!(!harness.hud.get_annotate_confirm_close());
    assert!(harness.hud.get_annotate_open());

    harness.key(slint::platform::Key::Escape);
    assert!(harness.hud.get_annotate_confirm_close());
    harness.settle();
    harness.click((discard_x, button_y));
    assert!(!harness.hud.get_annotate_open());

    harness.hud.invoke_open_annotate();
    assert!(harness.hud.get_annotate_open());
    harness.fit(DISPLAY.w, DISPLAY.h);
    harness.settle();
    harness.click((400.0, 300.0));
    harness.hud.invoke_annotate_toggle_fold();
    assert!(harness.hud.get_annotate_folded());
    harness.hud.invoke_annotate_send();
    assert!(!harness.hud.get_annotate_open());
    assert!(harness.hud.get_is_running());
}

fn sample_setup() -> OnboardingSnapshot {
    OnboardingSnapshot {
        platform: OnboardingPlatform::MacOs,
        items: Vec::new(),
        engines: Vec::new(),
        can_start: true,
        notice: String::new(),
    }
}

fn setup_card_appears_and_leaves_for_the_bar(platform: &HeadlessPlatform) {
    let harness = Harness::launch(
        platform,
        Arc::new(StandaloneController),
        Some(sample_setup()),
    );
    assert!(harness.hud.get_onboarding_open());
    let height = harness.hud.get_onboarding_height().ceil() as u32;
    assert!(height > BAR_HEIGHT_PT * 3, "card is {height} tall");
    assert_eq!(harness.position(), card_home(height));
    harness.fit(BAR_WIDTH_PT, height);
    assert!(harness.alpha_map().at(BAR_WIDTH_PT / 2, height / 2) > 0);

    harness.hud.invoke_finish_setup();
    harness.settle();
    assert!(!harness.hud.get_onboarding_open());
    assert_eq!(harness.position(), BAR_HOME);
    assert_eq!(harness.fit_floating(), BAR_HEIGHT_PT);
    assert_capsule_floats_on_transparency(&harness.alpha_map());

    harness.send(HudUpdate::SetOnboarding(Some(sample_setup())));
    harness.settle();
    assert!(harness.hud.get_onboarding_open());
    assert_eq!(harness.position(), card_home(height));

    harness.sender.step_aside().unwrap();
    harness.settle();
    assert_eq!(harness.position(), (12, card_home(height).1));

    harness.hud.invoke_skip_setup();
    harness.settle();
    assert_eq!(harness.position(), BAR_HOME);
}

fn handoff_bubble_answers_with_the_right_action(platform: &HeadlessPlatform) {
    let recorder = Arc::new(Recorder::default());
    let harness = Harness::launch(platform, recorder.clone(), None);
    let ask = || {
        HudUpdate::SetHandoff(Some(HudHandoff {
            request_id: "human-1".into(),
            prompt: "Gmail 로그인 화면이에요. 비밀번호와 2단계 인증을 직접 마친 뒤 알려주세요."
                .into(),
        }))
    };
    harness.send(ask());
    assert!(harness.hud.get_has_handoff());
    assert!(!harness.hud.get_bubbles_open());
    assert_eq!(harness.hud.get_phase_label(), "NeedsHuman");

    let height = harness.fit_floating();
    assert!(height > BAR_HEIGHT_PT * 2, "bubble adds {height}");
    harness.settle();
    let map = harness.alpha_map();
    assert!(map.row_is_clear(BAR_HEIGHT_PT + 1));
    let (left, top, right, bottom) = map.gold_bounds(BAR_HEIGHT_PT + 20, 90);
    assert!(
        right - left > 100 && bottom - top > 28,
        "a prominent button"
    );
    let middle = ((top + bottom) / 2) as f32;

    harness.click(((left + right) as f32 / 2.0, middle));
    assert_eq!(
        recorder.0.lock().unwrap().pop(),
        Some(HudAction::ResumeHumanInput {
            request_id: "human-1".into(),
            completed: true,
        })
    );
    assert!(!harness.hud.get_has_handoff());

    harness.send(ask());
    harness.fit_floating();
    harness.settle();
    harness.click((right as f32 + 40.0, middle));
    assert_eq!(
        recorder.0.lock().unwrap().pop(),
        Some(HudAction::ResumeHumanInput {
            request_id: "human-1".into(),
            completed: false,
        })
    );

    harness.send(ask());
    harness.send(HudUpdate::SetPhase {
        phase: HudRunPhase::Done,
        detail: String::new(),
    });
    assert!(!harness.hud.get_has_handoff());
    assert_eq!(harness.fit_floating(), BAR_HEIGHT_PT);
}

fn raise_from_the_runtime(shield: &Arc<HudShield>, points: Vec<Point>) {
    let shield = shield.clone();
    let raising = std::thread::spawn(move || shield.raise(&points));
    while !raising.is_finished() {
        pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    raising.join().unwrap();
}

fn a_run_collapses_the_stack_and_the_bar_keeps_out_of_the_way(platform: &HeadlessPlatform) {
    let harness = Harness::launch(platform, Arc::new(StandaloneController), None);
    let shield = Arc::new(HudShield::default());
    shield.attach(harness.sender.clone());

    harness.click(BADGE);
    assert!(harness.hud.get_bubbles_open());
    harness.hud.invoke_submit_composer("메일 확인해줘".into());
    assert!(harness.hud.get_is_running());
    assert!(!harness.hud.get_bubbles_open());
    harness.settle();
    assert_eq!(harness.position(), BAR_HOME);

    raise_from_the_runtime(&shield, vec![Point { x: 100, y: 700 }]);
    assert_eq!(harness.position(), BAR_HOME, "nothing was in the way");

    let target = Point { x: 720, y: 60 };
    raise_from_the_runtime(&shield, vec![target]);
    let (x, y) = harness.position();
    assert!(!Rect::new(x, y, BAR_WIDTH_PT, BAR_HEIGHT_PT).contains(target));
    shield.lower();
    harness.settle();
    assert_eq!(harness.position(), (x, y), "stays parked between actions");

    harness.send(HudUpdate::SetPhase {
        phase: HudRunPhase::Done,
        detail: String::new(),
    });
    harness.settle();
    assert_eq!(harness.position(), BAR_HOME);
    assert!(!harness.hud.get_bubbles_open());

    harness.hud.invoke_submit_composer("한 번 더".into());
    harness.settle();
    let waited = Instant::now();
    let blocked = shield.clone();
    std::thread::spawn(move || {
        blocked.raise(&[target]);
        blocked.lower();
    })
    .join()
    .unwrap();
    assert!(waited.elapsed() < Duration::from_secs(1), "never hangs");
    harness.settle();
    assert_eq!(harness.position(), BAR_HOME, "a late raise is dropped");
}

fn an_annotation_needs_content_and_its_note_never_leaks_into_the_next(platform: &HeadlessPlatform) {
    let harness = Harness::launch(platform, Arc::new(StandaloneController), None);
    harness.hud.invoke_open_annotate();
    harness.fit(DISPLAY.w, DISPLAY.h);
    harness.settle();
    harness.hud.set_annotate_summary_note("   ".into());
    harness.hud.invoke_annotate_send();
    assert!(harness.hud.get_annotate_open());

    for close in [
        HudWindow::invoke_annotate_escape as fn(&HudWindow),
        HudWindow::invoke_annotate_request_close,
        HudWindow::invoke_annotate_discard_close,
        HudWindow::invoke_annotate_send,
    ] {
        harness.hud.set_annotate_summary_note("이전 설명".into());
        close(&harness.hud);
        assert!(!harness.hud.get_annotate_open());
        harness.hud.invoke_open_annotate();
        assert!(harness.hud.get_annotate_open());
        assert_eq!(harness.hud.get_annotate_summary_note(), "");
    }
}

fn copied_text_reaches_the_clipboard(platform: &HeadlessPlatform) {
    let harness = Harness::launch(platform, Arc::new(StandaloneController), None);
    harness
        .sender
        .copy_text("npm install -g @openai/codex".into())
        .unwrap();
    pump();
    assert_eq!(*CLIPBOARD.lock().unwrap(), "npm install -g @openai/codex");
}

#[test]
fn hud_surfaces_behave_headlessly() {
    let platform = HeadlessPlatform::default();
    slint::platform::set_platform(Box::new(platform.clone())).expect("headless platform installs");
    floating_bar_expands_bubbles_and_annotates_the_whole_display(&platform);
    setup_card_appears_and_leaves_for_the_bar(&platform);
    handoff_bubble_answers_with_the_right_action(&platform);
    a_run_collapses_the_stack_and_the_bar_keeps_out_of_the_way(&platform);
    an_annotation_needs_content_and_its_note_never_leaks_into_the_next(&platform);
    copied_text_reaches_the_clipboard(&platform);
}
