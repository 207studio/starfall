pub mod annotate;
pub mod state;

use crate::annotate::{AnnotationKind, CloseOutcome};
use crate::state::{
    HudAction, HudController, HudFrame, HudLaunchConfig, HudMemoKind, HudState, HudSurfaceMode,
    HudUpdate,
};
use anyhow::Context as _;
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

slint::include_modules!();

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
            let maybe_frame = match &update {
                HudUpdate::EnterAnnotate(frame) => Some(frame.clone()),
                _ => None,
            };
            let mut guard = state.lock().expect("hud state poisoned");
            guard.apply_update(update);
            if let Some(frame) = maybe_frame {
                apply_frame_image(&window, &frame);
            }
            sync_window(&window, &guard, true);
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
        let guard = state.lock().expect("hud state poisoned");
        sync_window(&window, &guard, true);
    }

    wire_callbacks(&window, Arc::clone(&state), controller);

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
                sync_window(&win, &guard, true);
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
                    sync_window(&win, &guard, true);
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
                let sf = f64::from(win.window().scale_factor()).max(1.0);
                let pos = win.window().position();
                let size = win.window().size();
                let x = (f64::from(pos.x) / sf + (f64::from(size.width) / sf) * 0.42).round() as i32;
                let y = (f64::from(pos.y) / sf + (f64::from(size.height) / sf) - 32.0).round() as i32;
                Some(sf_protocol::Point { x, y })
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
                sync_window(&win, &guard, false);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_toggle_memo_drawer(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.memo_drawer_open = !guard.memo_drawer_open;
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &guard, false);
            }
        });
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
        window.on_add_memo(move |text, kind| {
            dispatch(HudAction::AddMemo {
                text: text.into(),
                kind: HudMemoKind::parse_kind(kind.as_str()),
            });
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_toggle_pin_memo(move |id| {
            dispatch(HudAction::TogglePinMemo { id: id.into() });
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_delete_memo(move |id| {
            dispatch(HudAction::DeleteMemo { id: id.into() });
        });
    }

    {
        let dispatch = dispatch.clone();
        window.on_open_annotate(move || dispatch(HudAction::OpenAnnotate));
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
                    sync_window(&win, &guard, true);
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
                sync_window(&win, &guard, true);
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
                    sync_window(&win, &guard, true);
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
                sync_window(&win, &guard, true);
            }
        });
    }

    {
        let weak = window.as_weak();
        let state = Arc::clone(&state);
        window.on_annotate_toggle_fold(move || {
            let mut guard = state.lock().expect("hud state poisoned");
            guard.annotation.folded = !guard.annotation.folded;
            if let Some(win) = weak.upgrade() {
                sync_window(&win, &guard, false);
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
                sync_window(&win, &guard, false);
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
                sync_window(&win, &guard, true);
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
                sync_window(&win, &guard, false);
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
                sync_window(&win, &guard, false);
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
                sync_window(&win, &guard, true);
            }
        });
    }
}

fn sync_window(window: &HudWindow, state: &HudState, sync_marks_model: bool) {
    window.set_dark_theme(state.dark);
    window.set_phase_label(SharedString::from(state.phase.label()));
    window.set_phase_tone(state.phase.badge_tone());
    window.set_is_running(state.phase.is_active());
    window.set_status_detail(SharedString::from(state.status_detail.as_str()));
    window.set_fast_mode(state.fast_mode);
    window.set_memo_open(state.memo_drawer_open);
    window.set_annotate_open(state.surface == HudSurfaceMode::Annotate);

    let chat_rows: Vec<ChatRow> = state
        .messages
        .iter()
        .map(|msg| ChatRow {
            id: SharedString::from(msg.id.as_str()),
            role: SharedString::from(msg.role.as_str()),
            text: SharedString::from(msg.text.as_str()),
            badge: SharedString::from(msg.badge.as_str()),
            status: SharedString::from(msg.status.as_str()),
            ok: msg.ok,
            failed: msg.failed,
        })
        .collect();
    window.set_messages(ModelRc::from(Rc::new(VecModel::from(chat_rows))));

    let memo_rows: Vec<MemoRow> = state
        .sorted_memos()
        .into_iter()
        .map(|memo| MemoRow {
            id: SharedString::from(memo.id),
            kind: SharedString::from(memo.kind.label_ko()),
            text: SharedString::from(memo.text),
            pinned: memo.pinned,
            timestamp: SharedString::from(memo.timestamp),
        })
        .collect();
    window.set_memos(ModelRc::from(Rc::new(VecModel::from(memo_rows))));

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
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
