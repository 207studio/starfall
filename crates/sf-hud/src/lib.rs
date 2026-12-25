pub mod annotate;
pub mod bubbles;
pub mod core_link;
pub mod instance;
pub mod native;
pub mod onboarding;
pub mod placement;
pub mod state;

use crate::annotate::{AnnotationKind, CloseOutcome};
use crate::onboarding::{OnboardingAction, OnboardingPlatform};
use crate::state::{
    HudAction, HudConnection, HudController, HudFrame, HudLaunchConfig, HudState, HudSurfaceMode,
    HudUpdate,
};
use anyhow::Context as _;
use sf_protocol::{Point, Rect};
use sf_runtime::DispatchShield;
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

slint::include_modules!();

const SURFACE_SETTLE: Duration = Duration::from_millis(70);
const GLIDE: Duration = Duration::from_millis(240);
const GLIDE_STEP: Duration = Duration::from_millis(16);
const SHIELD_WAIT: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub struct HudEventSender {
    weak: slint::Weak<HudWindow>,
    state: Arc<Mutex<HudState>>,
}

impl HudEventSender {
    pub fn send(&self, update: HudUpdate) -> anyhow::Result<()> {
        self.post(move |window, state| apply_on_ui(window, state, update))
    }

    pub fn send_if(
        &self,
        still_wanted: impl FnOnce() -> bool + Send + 'static,
        update: HudUpdate,
    ) -> anyhow::Result<()> {
        self.post(move |window, state| {
            if still_wanted() {
                apply_on_ui(window, state, update);
            }
        })
    }

    pub fn copy_text(&self, text: String) -> anyhow::Result<()> {
        self.post(move |window, _| window.invoke_copy_text(SharedString::from(text)))
    }

    pub fn step_aside(&self) -> anyhow::Result<()> {
        self.post(|window, state| {
            if state.surface == HudSurfaceMode::Onboarding {
                let height = onboarding_height(window);
                let display = surface_display(window, state, state.card_anchor);
                state.card_anchor = Some(placement::card_aside_origin(display, height));
                sync_window(window, state, false);
            }
        })
    }

    fn post(
        &self,
        task: impl FnOnce(&HudWindow, &mut HudState) + Send + 'static,
    ) -> anyhow::Result<()> {
        let weak = self.weak.clone();
        let state = Arc::clone(&self.state);
        slint::invoke_from_event_loop(move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            let mut guard = state.lock().expect("hud state poisoned");
            task(&window, &mut guard);
        })
        .map_err(|err| anyhow::anyhow!("failed to schedule HUD event loop update: {err}"))
    }
}

fn apply_on_ui(window: &HudWindow, state: &mut HudState, update: HudUpdate) {
    if let HudUpdate::EnterAnnotate(frame) = &update
        && state.surface == HudSurfaceMode::Capturing
    {
        apply_frame_image(window, frame);
    }
    let replaces_marks = matches!(update, HudUpdate::EnterAnnotate(_));
    state.apply_update(update);
    sync_window(window, state, replaces_marks);
}

#[derive(Default)]
pub struct HudShield {
    sender: Mutex<Option<HudEventSender>>,
    epoch: Arc<AtomicU64>,
}

impl HudShield {
    pub fn attach(&self, sender: HudEventSender) {
        *self.sender.lock().expect("hud shield poisoned") = Some(sender);
    }

    fn sender(&self) -> Option<HudEventSender> {
        self.sender.lock().expect("hud shield poisoned").clone()
    }

    pub fn raise_until(&self, action_points: &[Point], limit: Duration) {
        self.engage(action_points, action_points.is_empty(), Some(limit));
    }

    fn engage(&self, action_points: &[Point], veil: bool, limit: Option<Duration>) {
        let Some(sender) = self.sender() else {
            return;
        };
        let raised = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        let epoch = Arc::clone(&self.epoch);
        let points = action_points.to_vec();
        let expiry = sender.clone();
        let (applied, confirmation) = mpsc::sync_channel(1);
        let posted = sender.post(move |window, state| {
            if epoch.load(Ordering::SeqCst) == raised {
                state.shielded = true;
                state.shield_veil = veil;
                park_clear_of(window, state, &points);
                sync_window(window, state, false);
                if let Some(limit) = limit {
                    lower_after(expiry, epoch, raised, limit);
                }
            }
            let _ = applied.send(());
        });
        if posted.is_ok() {
            let _ = confirmation.recv_timeout(SHIELD_WAIT);
        }
    }
}

fn lower_after(sender: HudEventSender, epoch: Arc<AtomicU64>, raised: u64, limit: Duration) {
    slint::Timer::single_shot(limit, move || {
        let _ = sender.post(move |window, state| {
            if epoch.load(Ordering::SeqCst) == raised {
                state.shielded = false;
                state.shield_veil = false;
                sync_window(window, state, false);
            }
        });
    });
}

impl DispatchShield for HudShield {
    fn raise(&self, action_points: &[Point]) {
        self.engage(action_points, false, None);
    }

    fn lower(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        if let Some(sender) = self.sender() {
            let _ = sender.post(|window, state| {
                state.shielded = false;
                state.shield_veil = false;
                sync_window(window, state, false);
            });
        }
    }
}

pub fn create_hud_window(
    config: HudLaunchConfig,
    controller: Arc<dyn HudController>,
) -> anyhow::Result<(HudWindow, HudEventSender)> {
    let window = HudWindow::new().context("failed to initialize Slint HudWindow")?;
    apply_card_metrics(&window);
    let state = Arc::new(Mutex::new(HudState::from_config(&config)));

    {
        let mut guard = state.lock().expect("hud state poisoned");
        sync_window(&window, &mut guard, true);
    }

    wire_callbacks(&window, Arc::clone(&state), controller);
    place_when_mapped(&window, Arc::clone(&state));

    let sender = HudEventSender {
        weak: window.as_weak(),
        state,
    };
    Ok((window, sender))
}

pub fn run_hud(config: HudLaunchConfig, controller: Arc<dyn HudController>) -> anyhow::Result<()> {
    let (window, _sender) = create_hud_window(config, controller)?;
    window
        .run()
        .map_err(|err| anyhow::anyhow!("Slint HUD event loop failed: {err}"))
}

fn apply_card_metrics(window: &HudWindow) {
    let metrics = window.global::<CardMetrics>();
    metrics.set_width(annotate::CORNER_PANEL_WIDTH_PX);
    metrics.set_edge_margin(annotate::CORNER_PANEL_EDGE_MARGIN_PX);
    metrics.set_padding(annotate::CARD_PADDING_PX);
    metrics.set_header_height(annotate::CARD_HEADER_HEIGHT_PX);
    metrics.set_section_gap(annotate::CARD_SECTION_GAP_PX);
    metrics.set_row_height(annotate::CARD_ROW_HEIGHT_PX);
    metrics.set_row_gap(annotate::CARD_ROW_GAP_PX);
    metrics.set_visible_rows(annotate::CARD_VISIBLE_ROWS as i32);
    metrics.set_summary_height(annotate::CARD_SUMMARY_HEIGHT_PX);
    metrics.set_footer_height(annotate::CARD_FOOTER_HEIGHT_PX);
    metrics.set_badge_radius(annotate::POINT_BADGE_RADIUS_PX);
}

fn apply_frame_image(window: &HudWindow, frame: &HudFrame) {
    let expected_len = (frame.width as usize)
        .saturating_mul(frame.height as usize)
        .saturating_mul(4);
    if frame.width == 0 || frame.height == 0 || frame.rgba.len() != expected_len {
        window.set_annotate_frame(Image::default());
        return;
    }
    let buffer =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&frame.rgba, frame.width, frame.height);
    window.set_annotate_frame(Image::from_rgba8(buffer));
}

fn wire_callbacks(
    window: &HudWindow,
    state: Arc<Mutex<HudState>>,
    controller: Arc<dyn HudController>,
) {
    let dispatch = {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        let controller = Arc::clone(&controller);
        move |action: HudAction| {
            let mut guard = state.lock().expect("hud state poisoned");
            controller.on_action(action, &mut guard);
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, true);
            }
        }
    };

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        let controller = Arc::clone(&controller);
        window.on_submit_composer(move |raw| {
            let mut guard = state.lock().expect("hud state poisoned");
            if let Some(action) = guard.compose_submit_action(raw.as_str()) {
                controller.on_action(action, &mut guard);
                if let Some(win) = weak.upgrade() {
                    sync_window(&win, &mut guard, true);
                }
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        let controller = Arc::clone(&controller);
        window.on_composer_edited(move |raw| {
            let target = if raw.trim().is_empty() {
                None
            } else if let Some(win) = weak.upgrade() {
                native::frame(win.window()).map(|bar| {
                    let composer = Point {
                        x: bar.x + (placement::BAR_WIDTH_PT * 2 / 5) as i32,
                        y: bar.y + placement::BAR_HEIGHT_PT as i32 / 2,
                    };
                    placement::scale_point(composer, native::desktop_scale(win.window()))
                })
            } else {
                None
            };
            let mut guard = state.lock().expect("hud state poisoned");
            controller.on_action(HudAction::ComposerGaze { target }, &mut guard);
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_stop_requested(move || dispatch(HudAction::Stop));
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_toggle_fast(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.fast_mode = !guard.fast_mode;
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, false);
            }
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_toggle_bubbles(move || dispatch(HudAction::ToggleBubbles));
    }

    {
        let weak = window.as_weak();
        window.on_drag_started(move || {
            if let Some(win) = weak.upgrade() {
                native::begin_drag(win.window());
            }
        });
    }

    {
        let weak = window.as_weak();
        window.on_card_drag_started(move || {
            if let Some(win) = weak.upgrade() {
                native::begin_drag(win.window());
            }
        });
    }

    {
        let weak = window.as_weak();
        window.on_app_drag_started(move || {
            if let Some(win) = weak.upgrade() {
                native::begin_app_bundle_drag(win.window());
            }
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_handoff_decision(move |request_id, completed| {
            dispatch(HudAction::ResumeHumanInput {
                request_id: request_id.into(),
                completed,
            });
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_open_onboarding(move || dispatch(HudAction::OpenOnboarding));
    }

    {
        let dispatch = dispatch.clone();
        let step = move |step| dispatch(HudAction::Onboarding { step });
        let activate = step.clone();
        window.on_activate_item(move |id| {
            activate(OnboardingAction::ActivateItem { id: id.into() });
        });
        let select = step.clone();
        window.on_select_engine(move |id| {
            select(OnboardingAction::SelectEngine { id: id.into() });
        });
        let connect = step.clone();
        window.on_connect_engine(move |id| {
            connect(OnboardingAction::ConnectEngine { id: id.into() });
        });
        let recheck = step.clone();
        window.on_recheck_setup(move || recheck(OnboardingAction::Recheck));
        let finish = step.clone();
        window.on_finish_setup(move || finish(OnboardingAction::Finish));
        window.on_skip_setup(move || step(OnboardingAction::Skip));
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        let controller = Arc::clone(&controller);
        window.on_quit_requested(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            if controller.may_quit(&mut guard) {
                let _ = slint::quit_event_loop();
            } else if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, false);
            }
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_resume_requested(move || dispatch(HudAction::ResumeRun));
    }

    {
        let dispatch = dispatch.clone();
        window.on_toggle_theme(move || dispatch(HudAction::ToggleTheme));
    }

    {
        let dispatch = dispatch.clone();
        window.on_confirm_decision(move |id, allow| {
            dispatch(HudAction::Confirm {
                id: id.into(),
                allow,
            });
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_toggle_pin_bubble(move |id| {
            dispatch(HudAction::TogglePinBubble { id: id.into() });
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_dismiss_bubble(move |id| {
            dispatch(HudAction::DismissBubble { id: id.into() });
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_dismiss_all_bubbles(move || dispatch(HudAction::DismissAllBubbles));
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        let dispatch = dispatch.clone();
        window.on_open_annotate(move || {
            if let Some(win) = weak.upgrade() {
                let mut guard = state.lock().expect("hud state poisoned");
                place_bar(&win, &mut guard);
            }
            dispatch(HudAction::OpenAnnotate);
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        let controller = Arc::clone(&controller);
        window.on_escape_pressed(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            if guard.register_escape_tap(now_ms()) {
                controller.on_action(HudAction::Stop, &mut guard);
                if let Some(win) = weak.upgrade() {
                    sync_window(&win, &mut guard, true);
                }
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_pointer_up(move |x0, y0, x1, y1, sw, sh| {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.annotation.add_pointer_gesture(x0, y0, x1, y1, sw, sh);
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, true);
            }
        });
    }

    {
        let state = Arc::clone(&state);
        window.on_annotate_edit_note(move |id, note| {
            if let Ok(mark_id) = u32::try_from(id) {
                let mut guard = state.lock().expect("hud state poisoned");
                guard.annotation.update_note(mark_id, note.as_str());
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_delete_mark(move |id| {
            if let Ok(mark_id) = u32::try_from(id) {
                let mut guard = state.lock().expect("hud state poisoned");
                guard.annotation.remove_mark(mark_id);
                if let Some(win) = weak.upgrade() {
                    sync_window(&win, &mut guard, true);
                }
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_undo(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.annotation.undo();
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, true);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_toggle_fold(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.annotation.toggle_fold();
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, false);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_request_close(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            if guard.annotation.request_close() == CloseOutcome::CloseNow {
                guard.surface = HudSurfaceMode::Dock;
            }
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, false);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_discard_close(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.annotation = annotate::AnnotationSession::new();
            guard.surface = HudSurfaceMode::Dock;
            if let Some(win) = weak.upgrade() {
                win.set_annotate_summary_note(SharedString::default());
                sync_window(&win, &mut guard, true);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_cancel_close(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.annotation.confirm_close = false;
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, false);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_escape(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            if guard.annotation.handle_escape() == CloseOutcome::CloseNow {
                guard.surface = HudSurfaceMode::Dock;
            }
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, false);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        let controller = Arc::clone(&controller);
        window.on_annotate_send(move || {
            let summary: String = weak
                .upgrade()
                .map(|w| w.get_annotate_summary_note().into())
                .unwrap_or_default();
            let mut guard = state.lock().expect("hud state poisoned");
            let marks = guard.annotation.marks.clone();
            if !annotate::annotation_has_content(&marks, &summary) {
                return;
            }
            controller.on_action(
                HudAction::SendAnnotation {
                    marks,
                    note: summary,
                },
                &mut guard,
            );
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &mut guard, true);
            }
        });
    }
}

fn sync_onboarding(window: &HudWindow, state: &mut HudState) {
    if state.onboarding_shown == state.onboarding {
        return;
    }
    state.onboarding_shown = state.onboarding.clone();
    let Some(snapshot) = &state.onboarding else {
        return;
    };
    window.set_onboarding_platform(SharedString::from(match snapshot.platform {
        OnboardingPlatform::MacOs => "macos",
        OnboardingPlatform::Windows => "windows",
        OnboardingPlatform::Linux => "linux",
    }));
    let items: Vec<OnboardingItemRow> = snapshot
        .items
        .iter()
        .map(|item| OnboardingItemRow {
            id: SharedString::from(item.id.as_str()),
            label: SharedString::from(item.label.as_str()),
            detail: SharedString::from(item.detail.as_str()),
            ready: item.ready,
            required: item.required,
            action_label: SharedString::from(item.action_label.as_str()),
        })
        .collect();
    window.set_onboarding_items(ModelRc::from(Rc::new(VecModel::from(items))));
    let engines: Vec<OnboardingEngineRow> = snapshot
        .engines
        .iter()
        .map(|engine| OnboardingEngineRow {
            id: SharedString::from(engine.id.as_str()),
            name: SharedString::from(engine.display_name.as_str()),
            installed: engine.installed,
            ready: engine.ready,
            selected: engine.selected,
        })
        .collect();
    window.set_onboarding_engines(ModelRc::from(Rc::new(VecModel::from(engines))));
    window.set_onboarding_can_start(snapshot.can_start);
    window.set_onboarding_notice(SharedString::from(snapshot.notice.as_str()));
}

fn sync_window(window: &HudWindow, state: &mut HudState, sync_marks_model: bool) {
    let running = state.phase.is_active();
    if !running {
        return_from_parking(window, state);
    }
    native::set_capture_hidden(window.window(), state.run_in_progress);
    let yielding = state.shielded && state.confirmation.is_none() && state.handoff.is_none();
    native::set_click_through(window.window(), yielding);
    let ghosted = yielding && state.shield_veil && state.surface == HudSurfaceMode::Dock;
    if ghosted != state.ghosted {
        state.ghosted = ghosted;
        if state.surface == HudSurfaceMode::Dock {
            native::set_ghosted(window.window(), ghosted);
        }
    }
    sync_onboarding(window, state);

    match &state.handoff {
        Some(handoff) => {
            window.set_has_handoff(true);
            window.set_handoff_id(SharedString::from(handoff.request_id.as_str()));
            window.set_handoff_prompt(SharedString::from(handoff.prompt.as_str()));
            window.set_handoff_notice(SharedString::from(state.handoff_notice.as_str()));
        }
        None => {
            window.set_has_handoff(false);
            window.set_handoff_id(SharedString::default());
            window.set_handoff_prompt(SharedString::default());
            window.set_handoff_notice(SharedString::default());
        }
    }

    window.set_dark_theme(state.dark);
    window.set_glass_blur(native::supports_blur());
    window.set_phase_label(SharedString::from(state.phase.label()));
    window.set_phase_tone(state.phase.badge_tone());
    window.set_is_running(state.phase.is_active());
    window.set_status_detail(SharedString::from(state.status_detail.as_str()));
    window.set_fast_mode(state.fast_mode);
    window.set_setup_available(state.setup_available);
    window.set_connection_label(SharedString::from(
        state.connection.map_or("", HudConnection::label_ko),
    ));
    window.set_connection_ready(state.connection == Some(HudConnection::Connected));

    let bubble_rows: Vec<BubbleRow> = bubbles::project_bubbles(state)
        .into_iter()
        .map(|bubble| BubbleRow {
            id: SharedString::from(bubble.id),
            tone: SharedString::from(bubble.tone.as_str()),
            label: SharedString::from(bubble.label),
            text: SharedString::from(bubble.text),
            status: SharedString::from(bubble.status),
            ok: bubble.ok,
            failed: bubble.failed,
            pinned: bubble.pinned,
        })
        .collect();
    window.set_bubble_count(i32::try_from(bubble_rows.len()).unwrap_or(i32::MAX));
    window.set_bubbles(ModelRc::from(Rc::new(VecModel::from(bubble_rows))));
    window.set_bubbles_open(state.bubbles_open);
    window.set_bubbles_unread(state.bubbles_unread);

    match &state.confirmation {
        Some(confirm) => {
            window.set_has_confirmation(true);
            window.set_confirm_id(SharedString::from(confirm.id.as_str()));
            window.set_confirm_title(SharedString::from(confirm.title.as_str()));
            let detail = if state.confirm_notice.is_empty() {
                confirm.detail.clone()
            } else {
                format!("{}\n\n{}", state.confirm_notice, confirm.detail)
            };
            window.set_confirm_detail(SharedString::from(detail));
            window.set_confirm_risk(SharedString::from(confirm.risk_label.as_str()));
        }
        None => {
            window.set_has_confirmation(false);
            window.set_confirm_id(SharedString::default());
            window.set_confirm_title(SharedString::default());
            window.set_confirm_detail(SharedString::default());
            window.set_confirm_risk(SharedString::default());
        }
    }

    window.set_annotate_panel_corner(state.annotation.corner.as_index());
    window.set_annotate_panel_width(state.annotation.estimated_panel_width());
    window.set_annotate_panel_height(state.annotation.estimated_panel_height());
    window.set_annotate_folded(state.annotation.folded);
    window.set_annotate_can_undo(state.annotation.can_undo());
    window.set_annotate_confirm_close(state.annotation.confirm_close);

    if sync_marks_model {
        let mark_rows: Vec<MarkRow> = state
            .annotation
            .marks
            .iter()
            .map(|m| MarkRow {
                id: m.id as i32,
                is_region: m.kind == AnnotationKind::Region,
                x: m.x,
                y: m.y,
                w: m.w,
                h: m.h,
                note: SharedString::from(m.note.as_str()),
            })
            .collect();
        window.set_annotate_marks(ModelRc::from(Rc::new(VecModel::from(mark_rows))));
    }

    sync_surface(window, state);
}

fn place_when_mapped(window: &HudWindow, state: Arc<Mutex<HudState>>) {
    let weak = window.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(win) = weak.upgrade() {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.bar_placed = None;
            guard.card_placed = None;
            if guard.surface == HudSurfaceMode::Onboarding {
                place_card(&win, &mut guard);
            } else {
                place_bar(&win, &mut guard);
            }
        }
    });
}

fn sync_surface(window: &HudWindow, state: &mut HudState) {
    let was_annotating = window.get_annotate_open();
    window.set_onboarding_open(state.surface == HudSurfaceMode::Onboarding);
    match state.surface {
        HudSurfaceMode::Onboarding => {
            if state.bar_placed.is_some() || state.card_placed.is_some() {
                place_card(window, state);
            }
        }
        HudSurfaceMode::Capturing => native::set_veiled(window.window(), true),
        HudSurfaceMode::Annotate => {
            if !was_annotating {
                let display = state.display_bounds;
                native::set_veiled(window.window(), true);
                let logical = to_logical(window, display);
                window.set_display_width(logical.w as f32);
                window.set_display_height(logical.h as f32);
                window.set_annotate_summary_note(SharedString::from(
                    state.annotation.summary_note.as_str(),
                ));
                window.set_annotate_open(true);
                native::cover_display(window.window(), display);
                reveal_after_settle(window);
            }
        }
        HudSurfaceMode::Dock => {
            let card = state.card_placed.take();
            state.card_anchor = None;
            if was_annotating {
                native::set_veiled(window.window(), true);
                window.set_annotate_open(false);
                window.set_annotate_frame(Image::default());
                window.set_annotate_summary_note(SharedString::default());
                state.bar_placed = None;
                reveal_after_settle(window);
            }
            match card {
                Some(from) => return_from_card(window, state, from),
                None => place_bar(window, state),
            }
        }
    }
}

fn reveal_after_settle(window: &HudWindow) {
    let weak = window.as_weak();
    slint::Timer::single_shot(SURFACE_SETTLE, move || {
        if let Some(win) = weak.upgrade() {
            native::set_veiled(win.window(), false);
            native::refresh_shadow(win.window());
        }
    });
}

fn is_moving(state: &HudState) -> bool {
    state
        .moving_until
        .is_some_and(|until| Instant::now() < until)
}

fn dragged_to(window: &HudWindow, placed: Point) -> Option<Point> {
    let frame = native::frame(window.window())?;
    let moved = (frame.x - placed.x).abs() > 1 || (frame.y - placed.y).abs() > 1;
    moved.then_some(Point {
        x: frame.x,
        y: frame.y,
    })
}

fn track_dragged_bar(window: &HudWindow, state: &mut HudState) {
    if state.surface != HudSurfaceMode::Dock || is_moving(state) {
        return;
    }
    let Some(moved) = state
        .bar_placed
        .and_then(|placed| dragged_to(window, placed))
    else {
        return;
    };
    state.bar_anchor = Some(moved);
    state.bar_placed = Some(moved);
}

fn to_logical(window: &HudWindow, rect: Rect) -> Rect {
    placement::scale_rect(rect, 1.0 / native::desktop_scale(window.window()))
}

fn desktop_display(window: &HudWindow, state: &HudState, anchor: Option<Point>) -> Rect {
    let Some(at) = anchor.or(state.bar_anchor) else {
        return state.display_bounds;
    };
    let bar = Rect::new(
        at.x,
        at.y,
        placement::BAR_WIDTH_PT,
        placement::BAR_HEIGHT_PT,
    );
    let displays: Vec<Rect> = state
        .displays
        .iter()
        .map(|display| to_logical(window, *display))
        .collect();
    placement::display_for_bar(&displays, bar)
        .map_or(state.display_bounds, |index| state.displays[index])
}

fn surface_display(window: &HudWindow, state: &HudState, anchor: Option<Point>) -> Rect {
    to_logical(window, desktop_display(window, state, anchor))
}

fn floating_height(window: &HudWindow) -> u32 {
    window.get_floating_height().ceil().max(1.0) as u32
}

fn onboarding_height(window: &HudWindow) -> u32 {
    window.get_onboarding_height().ceil().max(1.0) as u32
}

fn bar_origin(window: &HudWindow, state: &mut HudState) -> (Point, Point) {
    state.display_bounds = desktop_display(window, state, None);
    let display = to_logical(window, state.display_bounds);
    let anchor = state
        .bar_anchor
        .unwrap_or_else(|| placement::default_bar_origin(display));
    let cards_above_stack = (window.get_confirm_extent() + window.get_handoff_extent())
        .ceil()
        .max(0.0) as u32;
    let stack_height = placement::stack_max_height(display, cards_above_stack);
    window.set_stack_max_height(stack_height as f32);
    let origin = placement::lifted_origin(display, anchor, floating_height(window));
    (anchor, origin)
}

fn place_bar(window: &HudWindow, state: &mut HudState) {
    track_dragged_bar(window, state);
    let (anchor, origin) = bar_origin(window, state);
    if state.bar_placed.is_none() {
        native::show_floating(window.window(), origin);
    } else if state.bar_placed != Some(origin) {
        native::move_floating(window.window(), origin);
    }
    state.bar_anchor = Some(anchor);
    state.bar_placed = Some(origin);
    refresh_shadow_after_settle(window);
}

fn place_card(window: &HudWindow, state: &mut HudState) {
    if !is_moving(state)
        && let Some(moved) = state
            .card_placed
            .and_then(|placed| dragged_to(window, placed))
    {
        state.card_anchor = Some(moved);
        state.card_placed = Some(moved);
    }
    let height = onboarding_height(window);
    let display = surface_display(window, state, state.card_anchor);
    let anchor = state
        .card_anchor
        .unwrap_or_else(|| placement::card_origin(display, height));
    let origin = placement::lifted_origin(display, anchor, height);
    match (state.card_placed, state.bar_placed) {
        (None, None) => native::show_floating(window.window(), origin),
        (None, Some(bar)) => start_glide(window, state, bar, origin),
        (Some(placed), _) if placed != origin => start_glide(window, state, placed, origin),
        _ => {}
    }
    state.card_anchor = Some(anchor);
    state.card_placed = Some(origin);
    refresh_shadow_after_settle(window);
}

fn return_from_card(window: &HudWindow, state: &mut HudState, from: Point) {
    let (anchor, origin) = bar_origin(window, state);
    start_glide(window, state, from, origin);
    state.bar_anchor = Some(anchor);
    state.bar_placed = Some(origin);
    refresh_shadow_after_settle(window);
}

fn start_glide(window: &HudWindow, state: &mut HudState, from: Point, to: Point) {
    state.moving_until = Some(Instant::now() + GLIDE + SURFACE_SETTLE);
    glide(window.as_weak(), from, to, Instant::now());
}

fn glide(weak: slint::Weak<HudWindow>, from: Point, to: Point, started: Instant) {
    let Some(window) = weak.upgrade() else {
        return;
    };
    let progress = started.elapsed().as_secs_f32() / GLIDE.as_secs_f32();
    native::move_floating(window.window(), placement::glide_point(from, to, progress));
    if progress < 1.0 {
        slint::Timer::single_shot(GLIDE_STEP, move || glide(weak, from, to, started));
    }
}

fn park_clear_of(window: &HudWindow, state: &mut HudState, action_points: &[Point]) {
    if state.surface != HudSurfaceMode::Dock {
        return;
    }
    track_dragged_bar(window, state);
    let Some(placed) = state.bar_placed else {
        return;
    };
    let occupied = Rect::new(
        placed.x,
        placed.y,
        placement::BAR_WIDTH_PT,
        floating_height(window),
    );
    let display = surface_display(window, state, Some(placed));
    let to_window_units = 1.0 / native::desktop_scale(window.window());
    let action_points: Vec<Point> = action_points
        .iter()
        .map(|point| placement::scale_point(*point, to_window_units))
        .collect();
    let Some(spot) = placement::parking_spot(display, occupied, &action_points) else {
        return;
    };
    let anchor = state.bar_anchor.unwrap_or(placed);
    state.park = Some(placement::Park::moving(state.park, anchor, spot));
    state.bar_anchor = Some(spot);
    state.moving_until = Some(Instant::now() + SURFACE_SETTLE);
}

fn return_from_parking(window: &HudWindow, state: &mut HudState) {
    if state.park.is_none() || state.surface != HudSurfaceMode::Dock {
        return;
    }
    track_dragged_bar(window, state);
    if let (Some(park), Some(anchor)) = (state.park.take(), state.bar_anchor) {
        let resting = park.resting_place(anchor);
        if resting != anchor {
            state.bar_anchor = Some(resting);
            state.moving_until = Some(Instant::now() + SURFACE_SETTLE);
        }
    }
}

fn refresh_shadow_after_settle(window: &HudWindow) {
    let weak = window.as_weak();
    slint::Timer::single_shot(SURFACE_SETTLE, move || {
        if let Some(win) = weak.upgrade() {
            native::refresh_shadow(win.window());
        }
    });
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
