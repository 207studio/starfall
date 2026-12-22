use sf_os::WindowInfo;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SurfaceVerdict {
    Allow,
    Deny { code: String, reason: String },
}

impl SurfaceVerdict {
    pub fn deny(code: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Deny {
            code: code.into(),
            reason: reason.into(),
        }
    }

    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

pub trait SurfacePolicy: Send + Sync {
    fn check_app(&self, app_or_bundle: &str) -> SurfaceVerdict;

    fn check_window(&self, window: &WindowInfo) -> SurfaceVerdict {
        self.check_app(&window.owner_name)
    }

    fn check_url(&self, url: &str) -> SurfaceVerdict;

    fn excluded_bundle_ids(&self) -> Vec<String> {
        Vec::new()
    }

    fn notify_own_window_acted(&self) {}
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AllowAllSurfacePolicy;

impl SurfacePolicy for AllowAllSurfacePolicy {
    fn check_app(&self, _app_or_bundle: &str) -> SurfaceVerdict {
        SurfaceVerdict::Allow
    }

    fn check_url(&self, _url: &str) -> SurfaceVerdict {
        SurfaceVerdict::Allow
    }
}
