use crate::policy::{AllowAllSurfacePolicy, SurfacePolicy, SurfaceVerdict};
use anyhow::{Context, Result, bail, ensure};
use sf_os::{OsBackend, RawFrame};
use sf_protocol::{Rect, UiTreeSnapshot};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameAudience {
    Agent,
    HumanPreview,
}

pub fn mask_rects(frame: &mut RawFrame, rects: &[Rect]) -> Result<()> {
    let d = &frame.display;
    ensure!(
        d.width_pt > 0.0 && d.height_pt > 0.0,
        "Invalid display dimensions"
    );
    let range = |start: i32, length: u32, origin: i32, pts: f32, px: u32| {
        let scale = f64::from(px) / f64::from(pts);
        let offset = f64::from(start) - f64::from(origin);
        let lo = (offset * scale).floor().max(0.0) as usize;
        let hi = ((offset + f64::from(length)) * scale).ceil().max(0.0) as usize;
        lo.min(px as usize)..hi.min(px as usize)
    };
    for r in rects {
        if r.w == 0 || r.h == 0 {
            continue;
        }
        let x = range(r.x, r.w, d.origin_x, d.width_pt, frame.width);
        let y = range(r.y, r.h, d.origin_y, d.height_pt, frame.height);
        for row in y {
            let offset = row
                .checked_mul(frame.bytes_per_row)
                .context("Invalid stride")?;
            let pixels = frame
                .bgra
                .get_mut(offset..)
                .and_then(|line| line.get_mut(x.start * 4..x.end * 4))
                .context("Invalid frame")?;
            pixels.fill(0);
        }
    }
    Ok(())
}

pub fn mask_secure_fields(frame: &mut RawFrame, tree: &UiTreeSnapshot) -> Result<()> {
    let rects: Vec<Rect> = tree
        .nodes
        .iter()
        .filter(|node| node.secure)
        .map(|node| node.bounds)
        .collect();
    mask_rects(frame, &rects)
}

#[derive(Clone)]
pub struct FrameSource {
    backend: Arc<dyn OsBackend>,
    policy: Arc<dyn SurfacePolicy>,
}

impl FrameSource {
    pub fn new(backend: Arc<dyn OsBackend>) -> Self {
        Self {
            backend,
            policy: Arc::new(AllowAllSurfacePolicy),
        }
    }

    pub fn with_policy(backend: Arc<dyn OsBackend>, policy: Arc<dyn SurfacePolicy>) -> Self {
        Self { backend, policy }
    }

    pub fn capture(
        &self,
        display_id: Option<u32>,
        target_app: Option<&str>,
        extra_exclude_bundle_ids: &[String],
        audience: FrameAudience,
    ) -> Result<(RawFrame, Option<UiTreeSnapshot>)> {
        if audience == FrameAudience::Agent
            && let Some(app) = target_app
            && let SurfaceVerdict::Deny { code, reason } = self.policy.check_app(app)
        {
            bail!("surface_denied:{code}: {reason}");
        }
        let mut excluded = self.policy.excluded_bundle_ids();
        for id in extra_exclude_bundle_ids {
            if !excluded.iter().any(|existing| existing.eq_ignore_ascii_case(id)) {
                excluded.push(id.clone());
            }
        }
        let mut frame = self.backend.capture_screen(display_id, &excluded)?;
        let tree = match self.backend.capture_tree(target_app, 1500) {
            Ok(tree) => Some(tree),
            Err(err) if audience == FrameAudience::Agent => return Err(err),
            Err(_) => None,
        };
        if let Some(tree_ref) = tree.as_ref() {
            if audience == FrameAudience::Agent
                && let SurfaceVerdict::Deny { code, reason } =
                    self.policy.check_app(&tree_ref.app_name)
            {
                bail!("surface_denied:{code}: {reason}");
            }
            mask_secure_fields(&mut frame, tree_ref)?;
        }
        if audience == FrameAudience::Agent
            && let Ok(windows) = self.backend.windows(None)
        {
            let denied_rects: Vec<Rect> = windows
                .iter()
                .filter(|w| !self.policy.check_window(w).is_allowed())
                .map(|w| w.bounds)
                .collect();
            if !denied_rects.is_empty() {
                mask_rects(&mut frame, &denied_rects)?;
            }
        }
        Ok((frame, tree))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_os::MockOsBackend;

    struct DenyApp(&'static str);
    impl SurfacePolicy for DenyApp {
        fn check_app(&self, app_or_bundle: &str) -> SurfaceVerdict {
            if app_or_bundle.eq_ignore_ascii_case(self.0) {
                SurfaceVerdict::deny("own_app", "protected host window")
            } else {
                SurfaceVerdict::Allow
            }
        }

        fn check_url(&self, _url: &str) -> SurfaceVerdict {
            SurfaceVerdict::Allow
        }
    }

    #[test]
    fn frame_source_always_masks_secure_fields_and_blocks_denied_surfaces() {
        let mock = Arc::new(MockOsBackend::new());
        let source = FrameSource::with_policy(mock.clone(), Arc::new(DenyApp("Constellation")));
        let (masked, tree) = source
            .capture(None, None, &[], FrameAudience::HumanPreview)
            .unwrap();
        let secure_node = tree
            .unwrap()
            .nodes
            .into_iter()
            .find(|n| n.secure)
            .expect("mock has password field");
        let cx = secure_node.bounds.center().x as usize;
        let cy = secure_node.bounds.center().y as usize;
        let offset = cy * masked.bytes_per_row + cx * 4;
        assert_eq!(&masked.bgra[offset..offset + 4], &[0, 0, 0, 0]);

        let denied_source = FrameSource::with_policy(mock, Arc::new(DenyApp("Directory")));
        assert!(
            denied_source
                .capture(None, None, &[], FrameAudience::Agent)
                .is_err()
        );
    }
}
