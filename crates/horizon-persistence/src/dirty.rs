use horizon_core::RegionId;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Per-region dirty generations.
///
/// A save captures `(region, generation)` before writing and clears the dirty
/// bit only if the generation is unchanged afterwards. A mutation that lands
/// while a save is in flight therefore stays dirty for the next cycle.
#[derive(Debug, Default)]
pub struct DirtyTracker {
    state: Mutex<BTreeMap<RegionId, u64>>,
}

impl DirtyTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the region dirty and returns its new generation.
    pub fn mark(&self, region: RegionId) -> u64 {
        let mut state = self.state.lock().expect("dirty tracker poisoned");
        let entry = state.entry(region).or_insert(0);
        *entry += 1;
        *entry
    }

    /// Marks every region in the iterator dirty.
    pub fn mark_all(&self, regions: impl IntoIterator<Item = RegionId>) {
        let mut state = self.state.lock().expect("dirty tracker poisoned");
        for region in regions {
            *state.entry(region).or_insert(0) += 1;
        }
    }

    pub fn generation(&self, region: RegionId) -> Option<u64> {
        self.state
            .lock()
            .expect("dirty tracker poisoned")
            .get(&region)
            .copied()
    }

    /// Snapshot of dirty regions in ascending `RegionId` order (lock order).
    pub fn take_dirty(&self) -> Vec<(RegionId, u64)> {
        let state = self.state.lock().expect("dirty tracker poisoned");
        state.iter().map(|(region, gen)| (*region, *gen)).collect()
    }

    pub fn is_dirty(&self, region: RegionId) -> bool {
        self.state
            .lock()
            .expect("dirty tracker poisoned")
            .contains_key(&region)
    }

    pub fn dirty_count(&self) -> usize {
        self.state.lock().expect("dirty tracker poisoned").len()
    }

    /// Clears the dirty bit only when no mutation happened since `generation`
    /// was captured. Returns whether the region is now clean.
    pub fn clear_if(&self, region: RegionId, generation: u64) -> bool {
        let mut state = self.state.lock().expect("dirty tracker poisoned");
        match state.get(&region) {
            Some(current) if *current == generation => {
                state.remove(&region);
                true
            }
            _ => false,
        }
    }
}
