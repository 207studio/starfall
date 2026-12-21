pub mod annotate;
pub mod bubbles;
pub mod native;
pub mod placement;
pub mod state;

use crate::annotate::{AnnotationKind, CloseOutcome};
use crate::state::{
    HudAction, HudController, HudFrame, HudLaunchConfig, HudState, HudSurfaceMode, HudUpdate,
};
use anyhow::Context as _;
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use sf_protocol::{Point, Rect};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

slint::include_modules!();

const SURFACE_SETTLE: Duration = Duration::from_millis(70);

#[derive(Clone)]
pub struct HudEventSender {
    weak: slint::Weak<HudWindow>,
    state: Arc<Mutex<HudState>>,
}

impl HudEventSender {
    pub fn send(&self, update: HudUpdate) -> anyhow::Result<()> {
        let weak = self.weak.clone();
        let state = Arc::clone(&self.state);
        slint::invoke_from_event_loop(move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            let mut guard = state.lock().expect("hud state poisoned");
            if let HudUpdate::EnterAnnotate(frame) = &update
                && guard.surface == HudSurfaceMode::Capturing
            {
                apply_frame_image(&window, frame);
            }
            let replaces_marks = matches!(
                update,
                HudUpdate::EnterAnnotate(_) | HudUpdate::ExitAnnotate
            );
            guard.apply_update(update);
            sync_window(&window, &mut guard, replaces_marks);
        })
        .map_err(|err| anyhow::anyhow!("failed to schedule HUD event loop update: {err}"))
    }
}

pub fn create_hud_window(
    config: HudLaunchConfig,
    controller: Arc<dyn HudController>,
) -> anyhow::Result<(HudWindow, HudEventSender)> {
    let window = HudWindow::new().context("failed to initialize Slint HudWindow")?;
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
                native::frame(win.window()).map(|bar| Point {
                    x: bar.x + (placement::BAR_WIDTH_PT * 2 / 5) as i32,
                    y: bar.y + placement::BAR_HEIGHT_PT as i32 / 2,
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

    window.on_quit_requested(|| {
        let _ = slint::quit_event_loop();
    });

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
            guard.annotation = annotate::AnnotationSession::new(guard.annotation.pointer_x_norm);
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
            controller.on_action(
                HudAction::SendAnnotation {
                    marks,
                    note: summary,
                },
                &mut guard,
            );
            if let Some(win) = weak.upgrade() {
                win.set_annotate_summary_note(SharedString::default());
                sync_window(&win, &mut guard, true);
            }
        });
    }
}

fn sync_window(window: &HudWindow, state: &mut HudState, sync_marks_model: bool) {
    window.set_dark_theme(state.dark);
    window.set_glass_blur(native::supports_blur());
    window.set_phase_label(SharedString::from(state.phase.label()));
    window.set_phase_tone(state.phase.badge_tone());
    window.set_is_running(state.phase.is_active());
    window.set_status_detail(SharedString::from(state.status_detail.as_str()));
    window.set_fast_mode(state.fast_mode);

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
            window.set_confirm_detail(SharedString::from(confirm.detail.as_str()));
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
            place_bar(&win, &mut guard);
        }
    });
}

fn sync_surface(window: &HudWindow, state: &mut HudState) {
    let was_annotating = window.get_annotate_open();
    match state.surface {
        HudSurfaceMode::Capturing => native::set_veiled(window.window(), true),
        HudSurfaceMode::Annotate => {
            if !was_annotating {
                let display = state.display_bounds;
                native::set_veiled(window.window(), true);
                window.set_display_width(display.w as f32);
                window.set_display_height(display.h as f32);
                window.set_annotate_open(true);
                native::cover_display(window.window(), display);
                reveal_after_settle(window);
            }
        }
        HudSurfaceMode::Dock => {
            if was_annotating {
                native::set_veiled(window.window(), true);
                window.set_annotate_open(false);
                window.set_annotate_frame(Image::default());
                state.bar_placed = None;
                reveal_after_settle(window);
            }
            place_bar(window, state);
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

fn track_dragged_bar(window: &HudWindow, state: &mut HudState) {
    if state.surface != HudSurfaceMode::Dock {
        return;
    }
    let Some(placed) = state.bar_placed else {
        return;
    };
    let Some(frame) = native::frame(window.window()) else {
        return;
    };
    if (frame.x - placed.x).abs() > 1 || (frame.y - placed.y).abs() > 1 {
        let moved = Point {
            x: frame.x,
            y: frame.y,
        };
        state.bar_anchor = Some(moved);
        state.bar_placed = Some(moved);
    }
}

fn place_bar(window: &HudWindow, state: &mut HudState) {
    track_dragged_bar(window, state);
    let anchor = state
        .bar_anchor
        .unwrap_or_else(|| placement::default_bar_origin(state.display_bounds));
    let bar = Rect::new(
        anchor.x,
        anchor.y,
        placement::BAR_WIDTH_PT,
        placement::BAR_HEIGHT_PT,
    );
    if let Some(index) = placement::display_for_bar(&state.displays, bar) {
        state.display_bounds = state.displays[index];
    }
    let confirm_height = window.get_confirm_extent().ceil().max(0.0) as u32;
    let stack_height = placement::stack_max_height(state.display_bounds, confirm_height);
    window.set_stack_max_height(stack_height as f32);
    let height = window.get_floating_height().ceil().max(1.0) as u32;
    let origin = placement::lifted_origin(state.display_bounds, anchor, height);
    if state.bar_placed.is_none() {
        native::show_floating(window.window(), origin);
    } else if state.bar_placed != Some(origin) {
        native::move_floating(window.window(), origin);
    }
    state.bar_anchor = Some(anchor);
    state.bar_placed = Some(origin);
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
