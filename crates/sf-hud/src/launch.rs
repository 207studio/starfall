use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

#[derive(Default)]
pub struct LaunchState {
    generation: AtomicU64,
    gate: Mutex<()>,
    pending: AtomicUsize,
}

impl LaunchState {
    pub fn hold(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn pending(&self) -> bool {
        self.pending.load(Ordering::SeqCst) > 0
    }

    pub fn begin(self: &Arc<Self>) -> Launch {
        self.pending.fetch_add(1, Ordering::SeqCst);
        Launch {
            generation: self.generation(),
            state: Arc::clone(self),
        }
    }

    pub fn current_after_gate(&self, generation: u64) -> bool {
        drop(self.hold());
        self.generation() == generation
    }

    pub fn cancel(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn stop<R>(&self, interrupt: impl FnOnce(), stop: impl FnOnce() -> R) -> R {
        let _gate = match self.gate.try_lock() {
            Ok(gate) => gate,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                interrupt();
                self.hold()
            }
        };
        stop()
    }
}

pub struct Launch {
    generation: u64,
    state: Arc<LaunchState>,
}

impl Launch {
    pub fn admit<R>(self, start: impl FnOnce() -> R) -> Option<R> {
        let _gate = self.state.hold();
        (self.state.generation() == self.generation).then(start)
    }
}

impl Drop for Launch {
    fn drop(&mut self) {
        self.state.pending.fetch_sub(1, Ordering::SeqCst);
    }
}
