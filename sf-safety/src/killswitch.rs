use sf_protocol::InputMode;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering::SeqCst};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum KillReason {
    DoubleEscape = 1,
    HumanInput,
    Manual,
}

#[derive(Debug, Default)]
pub struct KillSwitch {
    armed: AtomicBool,
    last_escape: AtomicI64,
    reason: AtomicU8,
}

impl KillSwitch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_escape(&self, now_ms: i64) -> bool {
        let last = self.last_escape.swap(now_ms, SeqCst);
        if self.armed.swap(true, SeqCst) && (0..=600).contains(&now_ms.saturating_sub(last)) {
            self.trip(KillReason::DoubleEscape);
        }
        self.is_tripped()
    }

    pub fn record_human_input(&self, mode: InputMode) -> bool {
        if mode != InputMode::Drive {
            return false;
        }
        self.trip(KillReason::HumanInput);
        true
    }

    pub fn is_tripped(&self) -> bool {
        self.reason.load(SeqCst) != 0
    }

    pub fn reason(&self) -> Option<KillReason> {
        match self.reason.load(SeqCst) {
            1 => Some(KillReason::DoubleEscape),
            2 => Some(KillReason::HumanInput),
            3 => Some(KillReason::Manual),
            _ => None,
        }
    }

    pub fn trip(&self, reason: KillReason) {
        let _ = self
            .reason
            .compare_exchange(0, reason as u8, SeqCst, SeqCst);
    }

    pub fn reset(&self) {
        self.armed.store(false, SeqCst);
        self.reason.store(0, SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_window_is_inclusive_and_reset_forgets_first_press() {
        let switch = KillSwitch::new();
        assert!(!switch.record_escape(0));
        assert!(!switch.record_escape(601));
        assert!(switch.record_escape(1201));
        assert_eq!(switch.reason(), Some(KillReason::DoubleEscape));
        switch.reset();
        assert_eq!(switch.reason(), None);
        assert!(!switch.record_escape(1202));
        assert!(!switch.record_escape(1000));
        assert!(switch.record_escape(1000));
    }

    #[test]
    fn only_drive_pauses_and_first_reason_wins_across_threads() {
        let switch = KillSwitch::new();
        assert!(!switch.record_human_input(InputMode::Background));
        assert!(!switch.record_human_input(InputMode::DryRun));
        assert!(!switch.is_tripped());
        std::thread::scope(|s| {
            s.spawn(|| assert!(switch.record_human_input(InputMode::Drive)));
        });
        switch.trip(KillReason::Manual);
        assert_eq!(switch.reason(), Some(KillReason::HumanInput));
        switch.reset();
        switch.trip(KillReason::Manual);
        assert!(switch.is_tripped());
        assert_eq!(switch.reason(), Some(KillReason::Manual));
    }
}
