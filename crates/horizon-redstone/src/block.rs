use crate::comparator::ComparatorMode;
use horizon_core::Direction;

/// Simplified 1.20.1 redstone block set sufficient for the parity scenarios.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Air,
    Solid,
    Dust {
        power: u8,
    },
    Lever {
        on: bool,
    },
    Torch {
        lit: bool,
        /// Side the torch is attached to (its input).
        input: Direction,
    },
    Repeater {
        facing: Direction,
        delay: u8,
        powered: bool,
        pending: Option<(u64, bool)>,
    },
    Observer {
        facing: Direction,
        pulse_until: u64,
        pending: Option<u64>,
        last_front: Option<u64>,
    },
    /// Redstone comparator. `facing` is the output side, `powered` the latched
    /// on state and `pending` the next latch deadline, following the
    /// [`Block::Repeater`] pattern. Semantics: [`crate::comparator`].
    Comparator {
        facing: Direction,
        mode: ComparatorMode,
        powered: bool,
        pending: Option<(u64, bool)>,
    },
}

impl Block {
    pub const AIR: Block = Block::Air;
    pub const SOLID: Block = Block::Solid;

    pub fn dust(power: u8) -> Self {
        Block::Dust {
            power: power.min(15),
        }
    }

    pub fn lever(on: bool) -> Self {
        Block::Lever { on }
    }

    pub fn torch(lit: bool, input: Direction) -> Self {
        Block::Torch { lit, input }
    }

    pub fn repeater(facing: Direction, delay: u8, powered: bool) -> Self {
        Block::Repeater {
            facing,
            delay: delay.max(1),
            powered,
            pending: None,
        }
    }

    pub fn observer(facing: Direction) -> Self {
        Block::Observer {
            facing,
            pulse_until: 0,
            pending: None,
            last_front: None,
        }
    }

    pub fn comparator(facing: Direction, mode: ComparatorMode, powered: bool) -> Self {
        Block::Comparator {
            facing,
            mode,
            powered,
            pending: None,
        }
    }

    pub fn is_dust(&self) -> bool {
        matches!(self, Block::Dust { .. })
    }

    pub fn is_comparator(&self) -> bool {
        matches!(self, Block::Comparator { .. })
    }

    pub fn is_device(&self) -> bool {
        matches!(
            self,
            Block::Lever { .. }
                | Block::Torch { .. }
                | Block::Repeater { .. }
                | Block::Observer { .. }
                | Block::Comparator { .. }
        )
    }

    pub fn is_air(&self) -> bool {
        matches!(self, Block::Air)
    }

    /// Strongest signal this block can emit. A comparator's analogue output is
    /// computed at dispatch time (see `crate::comparator`), so this reports the
    /// maximum a powered comparator can carry.
    pub fn power(&self) -> u8 {
        match self {
            Block::Dust { power } => *power,
            Block::Lever { on: true } => 15,
            Block::Repeater { powered: true, .. } => 15,
            Block::Torch { lit: true, .. } => 15,
            Block::Comparator { powered: true, .. } => 15,
            _ => 0,
        }
    }

    /// Stable signature of observable redstone state (used by observers and
    /// traces). Internal pending deadlines are deliberately excluded.
    pub fn signature(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |value: u8| {
            hash ^= u64::from(value);
            hash = hash.wrapping_mul(0x100_0000_01b3);
        };
        match self {
            Block::Air => mix(0),
            Block::Solid => mix(1),
            Block::Dust { power } => {
                mix(2);
                mix(*power);
            }
            Block::Lever { on } => {
                mix(3);
                mix(u8::from(*on));
            }
            Block::Torch { lit, input } => {
                mix(4);
                mix(u8::from(*lit));
                mix(input.index() as u8);
            }
            Block::Repeater {
                facing,
                delay,
                powered,
                ..
            } => {
                mix(5);
                mix(facing.index() as u8);
                mix(*delay);
                mix(u8::from(*powered));
            }
            Block::Observer {
                facing,
                pulse_until,
                ..
            } => {
                mix(6);
                mix(facing.index() as u8);
                mix(u8::from(*pulse_until != 0));
            }
            Block::Comparator {
                facing,
                mode,
                powered,
                ..
            } => {
                mix(7);
                mix(facing.index() as u8);
                mix(mode.index());
                mix(u8::from(*powered));
            }
        }
        hash
    }
}
