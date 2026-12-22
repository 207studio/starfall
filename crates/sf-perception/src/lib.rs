pub mod change_gate;
pub mod grounding;
pub mod pipeline;
pub mod resolve;
pub mod ring;
pub mod semantic;
pub mod som;
pub mod tile;

pub use change_gate::{ChangeGate, DirtyRegion, PixelFormat};
pub use grounding::{
    DEFAULT_VISION_AX_THRESHOLD, GroundedTarget, VisionGroundingRequest, build_grounding_request,
    needs_vision_grounding, parse_grounded_targets, parse_grounded_targets_scaled,
    render_grounded_ir,
};
pub use pipeline::{
    FREEFALL_TOKENS_PER_TURN, MIN_AX_COVERAGE, PerceptionEngine, RawFrameInput,
    SKYDIVE_TOKENS_PER_SECOND, active_window_crop,
};
pub use resolve::{TargetResolution, resolve_ax_target};
pub use ring::{AdaptiveCadence, BoundedFrameRing, FrameEntry};
pub use sf_protocol::escape_screen_fence;
pub use semantic::{
    ax_coverage, diff_trees, normalize_and_hash, render_delta, render_ir, stable_regression_hash,
    summarize_delta,
};
pub use som::{SomMark, SomOverlayResult, encode_som_overlay, render_som_legend};
pub use tile::{encode_dirty_tile, encode_full_keyframe, encode_zoomed_crop};

#[cfg(test)]
mod tests {
    use super::*;
    use sf_protocol::{DisplayInfo, PerceptionTier, Rect, UiDelta, UiNode, UiRole, UiTreeSnapshot};

    fn tree(ids: &[&str]) -> UiTreeSnapshot {
        UiTreeSnapshot {
            epoch: 1,
            seq: 1,
            timestamp_ms: 0,
            app_name: "Editor".into(),
            app_pid: 42,
            window_title: "Document".into(),
            display: DisplayInfo::default(),
            nodes: ids
                .iter()
                .map(|&id| UiNode {
                    ref_id: id.into(),
                    role: UiRole::Button,
                    name: "Search".into(),
                    value: None,
                    bounds: Rect::new(8, 12, 64, 24),
                    enabled: true,
                    focused: false,
                    secure: false,
                    actions: vec![],
                    children_count: 0,
                    parent: None,
                    depth: 0,
                })
                .collect(),
            hash: String::new(),
        }
    }

    #[test]
    fn password_changes_are_invisible_to_hash_ir_and_deltas() {
        let mut raw = tree(&[""]);
        raw.nodes[0].role = UiRole::TextField;
        raw.nodes[0].secure = true;
        raw.nodes[0].value = Some("secret-1".into());
        assert!(!render_ir(&raw).contains("secret"));
        let first = normalize_and_hash(raw.clone());
        assert_eq!(first.nodes[0].value, None);
        raw.seq += 1;
        raw.timestamp_ms += 500;
        raw.nodes[0].value = Some("secret-2".into());
        let second = normalize_and_hash(raw.clone());
        assert_eq!(first.hash, second.hash);
        assert_eq!(render_delta(&diff_trees(&first, &second)), "(unchanged)");
        raw.nodes[0].focused = true;
        for previous in [first, normalize_and_hash(tree(&[]))] {
            let delta = diff_trees(&previous, &raw);
            assert!(!serde_json::to_string(&delta).unwrap().contains("secret"));
            assert!(!render_delta(&delta).contains("secret"));
        }
    }

    #[test]
    fn refs_are_unique_stable_and_ir_is_one_line_per_node() {
        let mut raw = tree(&["", "@e1", " ", "@e1"]);
        raw.nodes[1].name = "A\nB".into();
        raw.nodes[1].value = Some("value\r\n".into());
        let saved = normalize_and_hash(raw);
        assert_eq!(
            saved
                .nodes
                .iter()
                .map(|node| node.ref_id.as_str())
                .collect::<Vec<_>>(),
            ["@e2", "@e1", "@e3", "@e4"]
        );
        let ir = render_ir(&saved);
        assert_eq!(ir.lines().count(), 4);
        assert_eq!(ir.lines().next(), Some("@e2 btn \"Search\" [8,12,64,24]"));
        assert_eq!(normalize_and_hash(saved.clone()), saved);
    }

    #[test]
    fn forty_percent_overlap_is_a_patch_with_focus() {
        let before = normalize_and_hash(tree(&["a", "b", "c", "d", "e"]));
        let mut after = tree(&["a", "b", "f", "g", "h"]);
        after.seq = 9;
        after.nodes[0].focused = true;
        let delta = diff_trees(&before, &normalize_and_hash(after.clone()));
        let UiDelta::Patch {
            added,
            updated,
            removed,
            focused_ref,
            seq,
            ..
        } = &delta
        else {
            panic!()
        };
        assert_eq!((*seq, added.len(), updated.len()), (9, 3, 1));
        assert_eq!(removed, &["c", "d", "e"]);
        assert_eq!(focused_ref.as_deref(), Some("a"));
        let text = render_delta(&delta);
        for marker in ["+f", "~a", "-c"] {
            assert!(text.lines().any(|line| line.starts_with(marker)));
        }
        after.nodes[1].ref_id = "i".into();
        assert!(matches!(
            diff_trees(&before, &normalize_and_hash(after)),
            UiDelta::Full(_)
        ));
    }

    fn frame(bytes: &[u8], timestamp_ms: i64) -> RawFrameInput<'_> {
        RawFrameInput {
            bytes,
            width: 256,
            height: 160,
            bytes_per_row: 1024,
            format: PixelFormat::Rgba,
            timestamp_ms,
        }
    }

    #[test]
    fn unchanged_costs_zero_and_small_edits_save_at_least_tenfold() {
        let mut engine = PerceptionEngine::default();
        let bytes = vec![0; 256 * 160 * 4];
        let mut ui = tree(&["", "", "", "", "", "", "", ""]);
        let (initial, _) = engine
            .process(ui.clone(), Some(frame(&bytes, 0)), false)
            .unwrap();
        assert!(initial.ax_coverage >= 0.35);
        assert!(initial.tile_jpeg_b64.is_none());
        ui.seq += 1;
        let (same, _) = engine
            .process(ui.clone(), Some(frame(&bytes, 500)), false)
            .unwrap();
        assert_eq!(same.estimated_tokens, 0);
        assert_eq!(same.baseline_video_tokens, 600);
        assert!(same.tile_jpeg_b64.is_none());
        ui.nodes[0].name = "Find".into();
        let (edit, ir) = engine
            .process(ui, Some(frame(&bytes, 1000)), false)
            .unwrap();
        assert_eq!(edit.tier, PerceptionTier::SemanticDiff);
        assert_eq!(ir.lines().count(), 1);
        assert!(ir.contains("Find"));
        assert!(edit.estimated_tokens > 0);
        assert!(10 * edit.estimated_tokens <= FREEFALL_TOKENS_PER_TURN);
    }

    #[test]
    fn coverage_tracks_window_area_and_named_controls() {
        let mut ui = tree(&["window", "button"]);
        ui.nodes[0].role = UiRole::Window;
        ui.nodes[0].bounds = Rect::new(0, 0, 1280, 800);
        let large = ax_coverage(&ui);
        assert!(large > 0.0 && large < 0.35);
        ui.nodes[0].bounds = Rect::new(0, 0, 400, 300);
        assert_eq!(ax_coverage(&ui), 1.0);
        ui.nodes[1].role = UiRole::Unknown;
        assert!(ax_coverage(&ui) < 0.35);
        ui.nodes[1].name.clear();
        assert_eq!(ax_coverage(&ui), 0.0);
        assert_eq!(ax_coverage(&tree(&[])), 0.0);
    }

    #[test]
    fn sparse_ax_uses_tiles_at_forty_five_percent_and_keyframes_above() {
        let mut engine = PerceptionEngine::new();
        let mut ui = tree(&["canvas"]);
        ui.nodes[0].role = UiRole::Image;
        let mut bytes = vec![0; 256 * 160 * 4];
        let (first, _) = engine
            .process(ui.clone(), Some(frame(&bytes, 0)), false)
            .unwrap();
        assert_eq!(first.tier, PerceptionTier::FullKeyframe);
        let (idle, text) = engine
            .process(ui.clone(), Some(frame(&bytes, 125)), false)
            .unwrap();
        assert!(idle.tile_jpeg_b64.is_none());
        assert_eq!(idle.estimated_tokens, 0);
        assert!(text.is_empty());
        ui.nodes[0].name = "New drawing".into();
        bytes[..72 * 1024].fill(255);
        let (tile, _) = engine
            .process(ui.clone(), Some(frame(&bytes, 250)), false)
            .unwrap();
        assert!(matches!(tile.delta, UiDelta::Patch { .. }));
        assert_eq!(tile.tier, PerceptionTier::DirtyTileVision);
        assert_eq!(tile.tile_bounds, Some(Rect::new(0, 0, 256, 72)));
        bytes[..73 * 1024].fill(128);
        let (full, _) = engine.process(ui, Some(frame(&bytes, 375)), false).unwrap();
        assert_eq!(full.tier, PerceptionTier::FullKeyframe);
    }

    #[test]
    fn forced_vision_respects_dirty_bounds_and_falls_back_when_still() {
        let mut engine = PerceptionEngine::new();
        let mut ui = tree(&["a", "b", "c", "d"]);
        let mut bytes = vec![0; 256 * 160 * 4];
        engine
            .process(ui.clone(), Some(frame(&bytes, 0)), false)
            .unwrap();
        ui.nodes[1].focused = true;
        bytes[..32].fill(255);
        let (tile, _) = engine
            .process(ui.clone(), Some(frame(&bytes, 100)), true)
            .unwrap();
        assert_eq!(tile.tier, PerceptionTier::DirtyTileVision);
        assert_eq!(tile.tile_bounds, Some(Rect::new(0, 0, 8, 1)));
        let (still, _) = engine.process(ui, Some(frame(&bytes, 200)), true).unwrap();
        assert_eq!(still.tier, PerceptionTier::FullKeyframe);
        assert!(still.tile_jpeg_b64.is_some());
    }

    #[test]
    fn invalid_frame_does_not_advance_tree_or_time_and_no_frame_allows_ax() {
        let mut engine = PerceptionEngine::new();
        let mut ui = tree(&[""]);
        ui.nodes[0].secure = true;
        ui.nodes[0].value = Some("hidden".into());
        let (first, ir) = engine.process(ui.clone(), None, true).unwrap();
        assert!(!ir.contains("hidden"));
        assert!(!serde_json::to_string(&first).unwrap().contains("hidden"));
        assert_eq!(first.tier, PerceptionTier::SemanticDiff);
        ui.nodes[0].focused = true;
        assert!(
            engine
                .process(ui.clone(), Some(frame(&[], 400)), true)
                .is_err()
        );
        ui.timestamp_ms = 1000;
        let (next, _) = engine.process(ui, None, false).unwrap();
        assert!(matches!(next.delta, UiDelta::Patch { .. }));
        assert_eq!(next.baseline_video_tokens, SKYDIVE_TOKENS_PER_SECOND);
    }

    #[test]
    fn pixel_only_changes_emit_just_the_changed_jpeg_then_promote_large_changes() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut engine = PerceptionEngine::default();
        let ui = tree(&["", "", "", "", "", "", "", ""]);
        let mut bytes = vec![0; 256 * 160 * 4];
        engine
            .process(ui.clone(), Some(frame(&bytes, 0)), false)
            .unwrap();
        for row in 40..56 {
            bytes[row * 1024 + 32 * 4..row * 1024 + 64 * 4].fill(255);
        }
        let (patch, _) = engine
            .process(ui.clone(), Some(frame(&bytes, 1000)), false)
            .unwrap();
        assert_eq!(patch.tier, PerceptionTier::DirtyTileVision);
        assert_eq!(patch.tile_bounds, Some(Rect::new(32, 40, 32, 16)));
        let jpeg = STANDARD.decode(patch.tile_jpeg_b64.unwrap()).unwrap();
        let image = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((image.width(), image.height()), (32, 16));
        assert!(patch.estimated_tokens < FREEFALL_TOKENS_PER_TURN);
        bytes.fill(255);
        let (full, _) = engine
            .process(ui, Some(frame(&bytes, 2000)), false)
            .unwrap();
        assert_eq!(full.tier, PerceptionTier::FullKeyframe);
        assert_eq!(full.estimated_tokens, FREEFALL_TOKENS_PER_TURN);
        assert_eq!(full.tile_bounds, Some(Rect::new(0, 0, 256, 160)));
        assert_eq!(full.tile_encoded_size, Some([256, 160]));
    }

    #[test]
    fn direct_blake3_hash_is_stable_domain_separated_and_field_sensitive() {
        let base = normalize_and_hash(tree(&["@e1"]));
        assert_eq!(base.hash.len(), 64);
        assert_eq!(normalize_and_hash(base.clone()).hash, base.hash);

        let mut mod_epoch = base.clone();
        mod_epoch.epoch += 1;
        assert_ne!(normalize_and_hash(mod_epoch).hash, base.hash);

        let mut mod_actions_split_a = base.clone();
        mod_actions_split_a.nodes[0].actions = vec!["a".into(), "b".into()];
        let mut mod_actions_split_b = base.clone();
        mod_actions_split_b.nodes[0].actions = vec!["ab".into()];
        assert_ne!(
            normalize_and_hash(mod_actions_split_a).hash,
            normalize_and_hash(mod_actions_split_b).hash
        );

        let mut mod_boundary_a = base.clone();
        mod_boundary_a.app_name = "ab".into();
        mod_boundary_a.window_title = "c".into();
        let mut mod_boundary_b = base.clone();
        mod_boundary_b.app_name = "a".into();
        mod_boundary_b.window_title = "bc".into();
        assert_ne!(
            normalize_and_hash(mod_boundary_a).hash,
            normalize_and_hash(mod_boundary_b).hash
        );

        let mut mod_children = base.clone();
        mod_children.nodes[0].children_count = 3;
        assert_ne!(normalize_and_hash(mod_children).hash, base.hash);

        let mut mod_display = base.clone();
        mod_display.display.origin_x = 1440;
        assert_ne!(normalize_and_hash(mod_display).hash, base.hash);
    }

    #[test]
    fn metadata_switches_always_emit_full_delta_never_patch() {
        let base = normalize_and_hash(tree(&["@e1", "@e2", "@e3", "@e4"]));

        let mut pid_changed = base.clone();
        pid_changed.app_pid += 1;
        assert!(matches!(
            diff_trees(&base, &normalize_and_hash(pid_changed)),
            UiDelta::Full(_)
        ));

        let mut app_changed = base.clone();
        app_changed.app_name = "Calculator".into();
        assert!(matches!(
            diff_trees(&base, &normalize_and_hash(app_changed)),
            UiDelta::Full(_)
        ));

        let mut title_changed = base.clone();
        title_changed.window_title = "Other Doc".into();
        assert!(matches!(
            diff_trees(&base, &normalize_and_hash(title_changed)),
            UiDelta::Full(_)
        ));

        let mut display_changed = base.clone();
        display_changed.display.scale_factor = 2.0;
        assert!(matches!(
            diff_trees(&base, &normalize_and_hash(display_changed)),
            UiDelta::Full(_)
        ));
    }

    #[test]
    fn summarize_delta_formats_compact_one_line_and_redacts_secure() {
        let unchanged = UiDelta::Unchanged {
            hash: "h".into(),
            seq: 1,
        };
        assert_eq!(summarize_delta(&unchanged, 5), "");

        let mut field = tree(&["@e69"]).nodes.pop().unwrap();
        field.role = UiRole::TextField;
        field.name = "필드\n편집".into();
        field.value = Some("3,973".into());

        let mut secret = tree(&["@e70"]).nodes.pop().unwrap();
        secret.role = UiRole::TextField;
        secret.name = "Password".into();
        secret.secure = true;
        secret.value = Some("super-secret-pw".into());

        let mut anon = tree(&["@e71"]).nodes.pop().unwrap();
        anon.name.clear();
        anon.value = None;

        let patch = UiDelta::Patch {
            base_hash: "a".into(),
            new_hash: "b".into(),
            seq: 2,
            added: vec![secret, anon],
            updated: vec![field],
            removed: vec!["@e1".into()],
            focused_ref: None,
        };
        let summary = summarize_delta(&patch, 4);
        assert!(!summary.contains('\n'));
        assert!(!summary.contains("super-secret-pw"));
        assert!(summary.contains("~@e69 \"필드 편집\"=\"3,973\""));
        assert!(summary.contains("+@e70 \"Password\""));
        assert!(!summary.contains("@e71"));

        let capped = summarize_delta(&patch, 1);
        assert!(capped.starts_with("~@e69 \"필드 편집\"=\"3,973\""));
        assert!(capped.contains("(+1 more)"));
        assert_eq!(summarize_delta(&patch, 0), "");

        let mut full_tree = tree(&["@e1", "@e2"]);
        full_tree.window_title = "Calc\nMain".into();
        let full_summary = summarize_delta(&UiDelta::Full(full_tree), 3);
        assert!(!full_summary.contains('\n'));
        assert!(full_summary.contains("Editor") && full_summary.contains("Calc Main"));
    }

    #[test]
    fn active_window_crop_and_process_with_crop_scale_retina_and_populate_encoded_size() {
        let mut ui = tree(&["win", "btn"]);
        ui.display = DisplayInfo {
            id: 1,
            width_px: 2880,
            height_px: 1800,
            width_pt: 1440.0,
            height_pt: 900.0,
            scale_factor: 2.0,
            origin_x: 1440,
            origin_y: 0,
        };
        ui.nodes[0].role = UiRole::Window;
        ui.nodes[0].bounds = Rect::new(1540, 100, 300, 400);
        let crop = active_window_crop(&ui, 2880, 1800).unwrap();
        assert_eq!(crop, Rect::new(184, 184, 632, 832));

        ui.nodes[0].bounds = Rect::new(1440, 0, 1440, 900);
        assert_eq!(active_window_crop(&ui, 2880, 1800), None);

        ui.nodes[0].bounds = Rect::new(1440, 0, 100, 100);
        assert_eq!(active_window_crop(&ui, 0, 1800), None);
        assert_eq!(active_window_crop(&tree(&["btn"]), 2880, 1800), None);

        let mut engine = PerceptionEngine::new();
        let bytes = vec![120u8; 256 * 160 * 4];
        let small_crop = Rect::new(16, 20, 80, 60);
        let (pkt, _) = engine
            .process_with_crop(
                tree(&["a", "b", "c", "d"]),
                Some(frame(&bytes, 0)),
                true,
                Some(small_crop),
            )
            .unwrap();
        assert_eq!(pkt.tier, PerceptionTier::DirtyTileVision);
        assert_eq!(pkt.tile_bounds, Some(small_crop));
        assert_eq!(pkt.tile_encoded_size, Some([80, 60]));
        assert!(pkt.tile_jpeg_b64.is_some());
    }

    #[test]
    fn stable_regression_hash_ignores_epoch_pid_display_and_secure_values() {
        let mut a = tree(&["@e1", "@e2"]);
        a.nodes[0].role = UiRole::Window;
        a.nodes[0].name = "Main".into();
        a.nodes[1].role = UiRole::TextField;
        a.nodes[1].name = "Password".into();
        a.nodes[1].secure = true;
        a.nodes[1].value = Some("secret-one".into());
        a.nodes[1].parent = Some(0);
        a.nodes[1].depth = 1;

        let mut b = a.clone();
        b.epoch = 9999;
        b.seq = 77;
        b.timestamp_ms = 123_456_789;
        b.app_pid = 8888;
        b.display.id = 4;
        b.display.scale_factor = 2.0;
        b.display.origin_x = 1440;
        b.nodes[1].value = Some("secret-two".into());

        assert_ne!(
            normalize_and_hash(a.clone()).hash,
            normalize_and_hash(b.clone()).hash
        );
        assert_eq!(stable_regression_hash(&a), stable_regression_hash(&b));

        b.nodes[1].name = "Confirm".into();
        assert_ne!(stable_regression_hash(&a), stable_regression_hash(&b));
    }
}
