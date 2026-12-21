use crate::OverlayCommand;
use std::io::BufRead;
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
    for line in std::io::stdin().lock().split(b'\n') {
        let Ok(line) = line else {
            break;
        };
        if matches!(serde_json::from_slice(&line), Ok(OverlayCommand::Quit)) {
            break;
        }
    }
    0
}
