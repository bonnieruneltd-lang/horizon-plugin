use crate::StoreError;
use horizon_blockentity::{decode_region_snapshot, encode_region_snapshot, BlockEntity};
use horizon_core::RegionId;

const MAGIC: &[u8; 4] = b"HZR1";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 4 + 4 + 4 + 8 + 8;

/// A validated region save file: region id, entities and an FNV-1a checksum
/// over the NBT payload.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub region: RegionId,
    pub entities: Vec<BlockEntity>,
}

impl Snapshot {
    pub fn new(region: RegionId, entities: Vec<BlockEntity>) -> Self {
        Self { region, entities }
    }

    pub fn checksum(&self) -> u64 {
        checksum(&self.payload())
    }

    fn payload(&self) -> Vec<u8> {
        horizon_nbt::to_bytes(&encode_region_snapshot(&self.entities))
    }
}

pub fn encode_snapshot(snapshot: &Snapshot) -> Vec<u8> {
    let payload = snapshot.payload();
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&snapshot.region.0.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&checksum(&payload).to_le_bytes());
    out.extend_from_slice(&payload);
    out
}

pub fn decode_snapshot(bytes: &[u8]) -> Result<Snapshot, StoreError> {
    if bytes.len() < HEADER_LEN {
        return Err(StoreError::Corruption("file shorter than header".into()));
    }
    if &bytes[0..4] != MAGIC {
        return Err(StoreError::Corruption("bad magic".into()));
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes"));
    if version != VERSION {
        return Err(StoreError::Corruption(format!(
            "unsupported version {version}"
        )));
    }
    let region = RegionId(u32::from_le_bytes(
        bytes[8..12].try_into().expect("4 bytes"),
    ));
    let len = u64::from_le_bytes(bytes[12..20].try_into().expect("8 bytes")) as usize;
    let expected = u64::from_le_bytes(bytes[20..28].try_into().expect("8 bytes"));
    let payload = bytes
        .get(HEADER_LEN..HEADER_LEN + len)
        .ok_or_else(|| StoreError::Corruption("truncated payload".into()))?;
    if checksum(payload) != expected {
        return Err(StoreError::Corruption("checksum mismatch".into()));
    }
    if bytes.len() != HEADER_LEN + len {
        return Err(StoreError::Corruption("trailing bytes".into()));
    }
    let named = horizon_nbt::from_bytes(payload)?;
    let entities = decode_region_snapshot(&named)?;
    Ok(Snapshot { region, entities })
}

pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}
