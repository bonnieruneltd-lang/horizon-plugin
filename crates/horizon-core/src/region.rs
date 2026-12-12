use std::fmt;

/// Identifier of a region. Regions are the unit of write ownership and are
/// always locked in ascending `RegionId` order.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct RegionId(pub u32);

impl RegionId {
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

impl fmt::Display for RegionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "region#{}", self.0)
    }
}

impl From<u32> for RegionId {
    fn from(value: u32) -> Self {
        Self(value)
    }
}

/// Region derived from a chunk coordinate. 32x32 chunk regions: 512 blocks.
pub const CHUNKS_PER_REGION: i32 = 32;
pub const BLOCKS_PER_REGION: i32 = CHUNKS_PER_REGION * 16;

/// Maps a block coordinate to a region. Regions tile the x/z plane.
pub fn region_of_block(x: i32, z: i32, regions_x: u32) -> RegionId {
    let rx = x.div_euclid(BLOCKS_PER_REGION) as u32;
    let rz = z.div_euclid(BLOCKS_PER_REGION) as u32;
    RegionId(rz.wrapping_mul(regions_x).wrapping_add(rx))
}
