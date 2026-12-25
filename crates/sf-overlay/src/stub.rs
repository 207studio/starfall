use crate::{OverlayCommand, read_commands};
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
    read_commands(std::io::stdin().lock()).any(|command| command == OverlayCommand::Quit);
    0
}
