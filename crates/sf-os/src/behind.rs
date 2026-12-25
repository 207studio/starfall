pub const NEEDS_FRONT_CODE: &str = "needs_front";
pub const AX_ENHANCED_ATTR: &str = "AXEnhancedUserInterface";
pub const AX_MANUAL_ATTR: &str = "AXManualAccessibility";

pub trait AxFlagTarget {
    fn flag(&self, attr: &str) -> Option<bool>;
    fn set_flag(&self, attr: &str, value: bool) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxEnhanceStatus {
    NotNeeded,
    VoiceOverActive,
    AlreadyOn,
    Refused,
    SetAndPendingRestore,
    Restored,
}

pub struct AxEnhanceGuard<'a, T: AxFlagTarget> {
    target: &'a T,
    status: AxEnhanceStatus,
    manual_enabled: bool,
}

impl<'a, T: AxFlagTarget> AxEnhanceGuard<'a, T> {
    pub fn acquire(target: &'a T, enable_manual: bool, voiceover: bool) -> Self {
        let manual_enabled = enable_manual && target.set_flag(AX_MANUAL_ATTR, true);
        let status = if voiceover {
            AxEnhanceStatus::VoiceOverActive
        } else if target.flag(AX_ENHANCED_ATTR) == Some(true) {
            AxEnhanceStatus::AlreadyOn
        } else if target.set_flag(AX_ENHANCED_ATTR, true) {
            AxEnhanceStatus::SetAndPendingRestore
        } else {
            AxEnhanceStatus::Refused
        };
        Self {
            target,
            status,
            manual_enabled,
        }
    }

    pub fn status(&self) -> AxEnhanceStatus {
        self.status
    }

    pub fn enabled_now(&self) -> bool {
        self.manual_enabled || self.status == AxEnhanceStatus::SetAndPendingRestore
    }

    pub fn put_back(&mut self) {
        if self.status == AxEnhanceStatus::SetAndPendingRestore {
            self.target.set_flag(AX_ENHANCED_ATTR, false);
            self.status = AxEnhanceStatus::Restored;
        }
    }
}

impl<T: AxFlagTarget> Drop for AxEnhanceGuard<'_, T> {
    fn drop(&mut self) {
        self.put_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeAx {
        enhanced: RefCell<Option<bool>>,
        refuse_set: bool,
        writes: RefCell<Vec<(String, bool)>>,
    }

    impl FakeAx {
        fn new(initial: Option<bool>, refuse_set: bool) -> Self {
            Self {
                enhanced: RefCell::new(initial),
                refuse_set,
                writes: RefCell::new(Vec::new()),
            }
        }
    }

    impl AxFlagTarget for FakeAx {
        fn flag(&self, attr: &str) -> Option<bool> {
            (attr == AX_ENHANCED_ATTR)
                .then(|| *self.enhanced.borrow())
                .flatten()
        }

        fn set_flag(&self, attr: &str, value: bool) -> bool {
            if self.refuse_set && attr == AX_ENHANCED_ATTR {
                return false;
            }
            self.writes.borrow_mut().push((attr.to_owned(), value));
            if attr == AX_ENHANCED_ATTR {
                *self.enhanced.borrow_mut() = Some(value);
            }
            true
        }
    }

    #[test]
    fn ax_enhance_guard_protects_voiceover_and_restores_only_what_it_turned_on() {
        let vo_target = FakeAx::new(Some(false), false);
        {
            let guard = AxEnhanceGuard::acquire(&vo_target, true, true);
            assert_eq!(guard.status(), AxEnhanceStatus::VoiceOverActive);
        }
        assert_eq!(*vo_target.enhanced.borrow(), Some(false));
        assert!(
            !vo_target
                .writes
                .borrow()
                .iter()
                .any(|(k, _)| k == AX_ENHANCED_ATTR)
        );

        let already_on = FakeAx::new(Some(true), false);
        {
            let guard = AxEnhanceGuard::acquire(&already_on, false, false);
            assert_eq!(guard.status(), AxEnhanceStatus::AlreadyOn);
        }
        assert_eq!(*already_on.enhanced.borrow(), Some(true));
        assert!(already_on.writes.borrow().is_empty());

        let was_off = FakeAx::new(Some(false), false);
        {
            let guard = AxEnhanceGuard::acquire(&was_off, true, false);
            assert_eq!(guard.status(), AxEnhanceStatus::SetAndPendingRestore);
            assert_eq!(*was_off.enhanced.borrow(), Some(true));
        }
        assert_eq!(*was_off.enhanced.borrow(), Some(false));
        assert_eq!(
            was_off.writes.borrow().as_slice(),
            &[
                (AX_MANUAL_ATTR.to_owned(), true),
                (AX_ENHANCED_ATTR.to_owned(), true),
                (AX_ENHANCED_ATTR.to_owned(), false),
            ]
        );
    }
}
