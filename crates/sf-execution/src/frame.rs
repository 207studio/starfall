use crate::policy::{AllowAllSurfacePolicy, PolicyBackend, SurfacePolicy};
use anyhow::{Context, Result, ensure};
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

pub(crate) fn secure_rects(tree: &UiTreeSnapshot) -> impl Iterator<Item = Rect> {
    tree.nodes
        .iter()
        .filter(|node| node.secure)
        .map(|node| node.bounds)
}

pub fn mask_secure_fields(frame: &mut RawFrame, tree: &UiTreeSnapshot) -> Result<()> {
    mask_rects(frame, &secure_rects(tree).collect::<Vec<_>>())
}

#[derive(Clone)]
pub struct FrameSource {
    guard: PolicyBackend,
}

impl FrameSource {
    pub fn new(backend: Arc<dyn OsBackend>) -> Self {
        Self::with_policy(backend, Arc::new(AllowAllSurfacePolicy))
    }

    pub fn with_policy(backend: Arc<dyn OsBackend>, policy: Arc<dyn SurfacePolicy>) -> Self {
        Self {
            guard: PolicyBackend::new(backend, policy),
        }
    }

    pub fn capture(
        &self,
        display_id: Option<u32>,
        target_app: Option<&str>,
        extra_exclude_bundle_ids: &[String],
        audience: FrameAudience,
    ) -> Result<(RawFrame, UiTreeSnapshot)> {
        let tree = match audience {
            FrameAudience::Agent => self.guard.capture_tree(target_app, 1500)?,
            FrameAudience::HumanPreview => self.guard.inner.capture_tree(target_app, 1500)?,
        };
        let frame =
            self.guard
                .capture_for(audience, display_id, extra_exclude_bundle_ids, Some(&tree))?;
        Ok((frame, tree))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::SurfaceVerdict;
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
                .capture(None, None, &[], FrameAudience::HumanPreview)
                .is_ok()
        );
        assert!(
            denied_source
                .capture(None, None, &[], FrameAudience::Agent)
                .is_err()
        );
    }

    #[test]
    fn human_preview_returns_the_tree_error_instead_of_an_unmasked_frame() {
        let source = FrameSource::new(Arc::new(MockOsBackend::new()));
        assert!(
            source
                .capture(None, Some("Missing"), &[], FrameAudience::HumanPreview)
                .is_err()
        );
    }
}
