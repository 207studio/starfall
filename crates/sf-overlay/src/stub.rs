use crate::OverlayCommand;
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct PlatformOverlay;

impl PlatformOverlay {
    pub(crate) fn spawn() -> Option<Arc<Self>> {
        None
    }

    pub(crate) fn is_active(&self) -> bool {
        false
    }

    pub(crate) fn send(&self, _cmd: &OverlayCommand) {}
}

pub(crate) fn run() -> i32 {
    0
}
