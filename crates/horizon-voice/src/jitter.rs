use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JitterFrame {
    pub sequence: u32,
    pub timestamp_ms: u32,
    pub payload: Vec<u8>,
}

/// Client-mod playout buffer: reorders Opus frames by sequence, releases them
/// after `target_delay_ms` to absorb network jitter, and drops frames that
/// arrive after their sequence was already played.
#[derive(Debug, Clone)]
pub struct JitterBuffer {
    target_delay_ms: u16,
    frames: BTreeMap<u32, JitterFrame>,
    played_through: Option<u32>,
    dropped_late: u64,
}

impl JitterBuffer {
    pub fn new(target_delay_ms: u16) -> Self {
        Self {
            target_delay_ms,
            frames: BTreeMap::new(),
            played_through: None,
            dropped_late: 0,
        }
    }

    pub fn target_delay_ms(&self) -> u16 {
        self.target_delay_ms
    }

    pub fn buffered(&self) -> usize {
        self.frames.len()
    }

    pub fn dropped_late(&self) -> u64 {
        self.dropped_late
    }

    pub fn push(&mut self, frame: JitterFrame) -> bool {
        if self
            .played_through
            .is_some_and(|played| frame.sequence <= played)
            || self.frames.contains_key(&frame.sequence)
        {
            self.dropped_late += 1;
            return false;
        }
        self.frames.insert(frame.sequence, frame);
        true
    }

    /// Returns frames that have reached their playout deadline, in sequence
    /// order, and removes them from the buffer.
    pub fn pop_ready(&mut self, now_ms: u32) -> Vec<JitterFrame> {
        if now_ms < u32::from(self.target_delay_ms) {
            return Vec::new();
        }
        let deadline = now_ms - u32::from(self.target_delay_ms);
        let ready: Vec<u32> = self
            .frames
            .iter()
            .filter(|(_, frame)| frame.timestamp_ms <= deadline)
            .map(|(sequence, _)| *sequence)
            .collect();
        let popped: Vec<JitterFrame> = ready
            .into_iter()
            .filter_map(|sequence| self.frames.remove(&sequence))
            .collect();
        if let Some(last) = popped.last() {
            self.played_through = Some(
                self.played_through
                    .map_or(last.sequence, |played| played.max(last.sequence)),
            );
        }
        popped
    }

    pub fn clear(&mut self) {
        self.frames.clear();
        self.played_through = None;
    }
}
