use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameEntry {
    pub seq: u64,
    pub timestamp_ms: i64,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

pub struct BoundedFrameRing {
    frames: VecDeque<FrameEntry>,
    used: usize,
    budget: usize,
}

impl Default for BoundedFrameRing {
    fn default() -> Self {
        Self::new(8 * 1024 * 1024)
    }
}

impl BoundedFrameRing {
    pub fn new(capacity_bytes: usize) -> Self {
        Self {
            frames: VecDeque::new(),
            used: 0,
            budget: capacity_bytes,
        }
    }

    pub fn push(&mut self, mut frame: FrameEntry) -> bool {
        let size = frame.bytes.len();
        if size == 0 || size > self.budget {
            return false;
        }
        while self.used > self.budget - size {
            let oldest = self
                .frames
                .pop_front()
                .expect("nonzero usage requires a frame");
            self.used -= oldest.bytes.len();
        }
        frame.bytes.shrink_to_fit();
        self.frames.push_back(frame);
        self.used += size;
        true
    }

    pub fn bytes_used(&self) -> usize {
        self.used
    }

    pub fn capacity_bytes(&self) -> usize {
        self.budget
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn latest(&self) -> Option<&FrameEntry> {
        self.frames.back()
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AdaptiveCadence;

impl AdaptiveCadence {
    pub fn next_poll_delay_ms(
        &self,
        changed: bool,
        active_task: bool,
        since_action_ms: u64,
    ) -> Option<u64> {
        if changed || since_action_ms < 500 {
            Some(125)
        } else if active_task {
            Some(500)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u64, size: usize) -> FrameEntry {
        FrameEntry {
            seq,
            timestamp_ms: seq as i64,
            width: 1,
            height: 1,
            bytes: vec![0; size],
        }
    }

    #[test]
    fn strict_budget_after_a_thousand_pushes() {
        let mut ring = BoundedFrameRing::default();
        assert_eq!(ring.capacity_bytes(), 8 * 1024 * 1024);
        for seq in 1..=1000 {
            assert!(ring.push(frame(seq, 32 * 1024)));
            assert!(ring.bytes_used() <= ring.capacity_bytes());
            assert_eq!(ring.len(), (seq as usize).min(256));
            assert_eq!(ring.latest().unwrap().seq, seq);
        }
        assert_eq!(ring.bytes_used(), ring.capacity_bytes());
    }

    #[test]
    fn refuses_oversize_without_eviction_and_evicts_oldest_first() {
        let mut ring = BoundedFrameRing::new(10);
        assert!(ring.push(frame(1, 6)));
        assert!(ring.push(frame(2, 4)));
        assert!(!ring.push(frame(3, 11)));
        assert_eq!(ring.latest().unwrap().seq, 2);
        assert_eq!((ring.len(), ring.bytes_used()), (2, 10));
        assert!(ring.push(frame(4, 5)));
        assert_eq!((ring.len(), ring.bytes_used()), (2, 9));
        assert!(ring.push(frame(5, 10)));
        assert_eq!((ring.len(), ring.bytes_used()), (1, 10));
        assert!(!BoundedFrameRing::new(0).push(frame(6, 1)));
    }

    #[test]
    fn idle_typing_motion_and_burst() {
        let cadence = AdaptiveCadence;
        assert_eq!(cadence.next_poll_delay_ms(false, false, 500), None);
        assert_eq!(cadence.next_poll_delay_ms(false, true, 500), Some(500));
        assert_eq!(cadence.next_poll_delay_ms(true, true, 2500), Some(125));
        assert_eq!(cadence.next_poll_delay_ms(false, true, 0), Some(125));
    }
}
