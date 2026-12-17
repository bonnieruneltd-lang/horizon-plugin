//! Vanilla redstone comparator semantics (Feature C).
//!
//! # Rules
//!
//! The comparator has a front (`facing`), a rear (`facing.opposite()`) and two
//! sides perpendicular to the front. Only the *strongest* of the two side
//! inputs is used, and the documented vanilla rule is:
//!
//! - the output is `0` when the rear input is `0`;
//! - the output is `0` when the strongest side input is greater than the rear;
//! - compare mode outputs the rear input (pass-through);
//! - subtract mode outputs `rear - strongest side`, saturating at `0`.
//!
//! That collapses to [`output`]:
//!
//! ```text
//! Compare  => if rear >= side_max { rear } else { 0 }
//! Subtract => rear.saturating_sub(side_max)
//! ```
//!
//! # Tick unit
//!
//! One engine tick is one **redstone tick** (two game ticks at 20 TPS); it is
//! the unit `Block::Repeater::delay` already uses. [`DELAY_TICKS`] is `1`, so a
//! comparator latches its on transition one engine tick after observing a
//! change. Because the engine also spends one tick propagating the rear dust,
//! an input change reaches the output side after two engine ticks. The server
//! region loop must therefore drive the engine once per redstone tick.
//!
//! The off transition is not latched (the analogue value is derived from live
//! inputs, not stored on the block), which is recorded as a known gap.
//!
//! # Container signal
//!
//! Containers are read by the adapter, never here. [`ContainerSignal`] is the
//! hand-off trait and [`container_signal`] is the documented vanilla fullness
//! formula:
//!
//! ```text
//! signal = floor( (sum of count / min(container_max_stack, item_max_stack))
//!                  / slots * 14 )
//!          + (1 if the container is not empty else 0)
//! ```
//!
//! Empty containers output `0`; non-empty containers output `1..=15`.
//!
//! # Known gaps
//!
//! Comparator locking (a repeater/comparator pointing into a side), solid-block
//! (strong/weak) powering, direct device-to-device reads other than comparators,
//! containers/jukebox/lectern/composter/cauldron/cake/beehive/respawn anchor/
//! end portal frame/entity-container readings and analogue output into devices
//! are not modelled. See `docs/feature-comparators.md`.

use horizon_core::Direction;
use serde::{Deserialize, Serialize};

/// Compare/subtract mode of a comparator (vanilla `ComparatorMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComparatorMode {
    Compare,
    Subtract,
}

impl ComparatorMode {
    /// Stable discriminant used by `Block::signature`.
    pub const fn index(self) -> u8 {
        match self {
            ComparatorMode::Compare => 0,
            ComparatorMode::Subtract => 1,
        }
    }
}

/// Engine ticks between observing a comparator's inputs and latching its on
/// transition. One engine tick is one redstone tick.
pub const DELAY_TICKS: u64 = 1;

/// Maximum comparator-to-comparator read hops. A read at this depth yields `0`
/// so feedback loops terminate deterministically instead of recursing forever.
pub const MAX_READ_DEPTH: u8 = 16;

/// The two side input directions of a comparator, clockwise first.
pub fn sides(facing: Direction) -> [Direction; 2] {
    match facing {
        Direction::North => [Direction::East, Direction::West],
        Direction::East => [Direction::South, Direction::North],
        Direction::South => [Direction::West, Direction::East],
        Direction::West => [Direction::North, Direction::South],
        // Vanilla comparators never face vertically; this deterministic
        // fallback keeps the block model total.
        Direction::Up | Direction::Down => [Direction::North, Direction::South],
    }
}

/// Documented comparator output for a rear input and the strongest side input.
pub fn output(mode: ComparatorMode, rear: u8, strongest_side: u8) -> u8 {
    match mode {
        ComparatorMode::Compare => {
            if rear >= strongest_side {
                rear
            } else {
                0
            }
        }
        ComparatorMode::Subtract => rear.saturating_sub(strongest_side),
    }
}

/// Adapter hand-off for container readings. The integrator implements this on
/// its container views; `None` means "not a container", `Some(0)` an empty one.
pub trait ContainerSignal {
    fn full_signal(&self) -> Option<u8>;
}

/// Documented vanilla container fullness formula. `contents` yields
/// `(count, effective_max_stack)` per occupied slot, where the effective max
/// stack is `min(container_max_stack, item_max_stack)`.
///
/// Returns `None` when `slots` is `0`, `Some(0)` for an empty container and
/// otherwise the formula result clamped to `1..=15`.
pub fn container_signal<I>(contents: I, slots: usize) -> Option<u8>
where
    I: IntoIterator<Item = (u32, u32)>,
{
    if slots == 0 {
        return None;
    }
    let mut fullness = 0.0f64;
    let mut occupied = false;
    for (count, max_stack) in contents {
        let max_stack = max_stack.max(1);
        if count == 0 {
            continue;
        }
        let count = count.min(max_stack);
        fullness += f64::from(count) / f64::from(max_stack);
        occupied = true;
    }
    if !occupied {
        return Some(0);
    }
    let fullness = fullness / slots as f64;
    let signal = (fullness * 14.0).floor() as u32 + 1;
    Some(signal.clamp(1, 15) as u8)
}

/// Comparator feature flag. Shipped disabled: disabled comparators are inert
/// and behave exactly like a solid block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ComparatorSettings {
    pub enabled: bool,
}
