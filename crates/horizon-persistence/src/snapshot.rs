use crate::StoreError;
use horizon_blockentity::{decode_region_snapshot, encode_region_snapshot, BlockEntity};
use horizon_core::RegionId;

const MAGIC: &[u8; 4] = b"HZR1";
const LEGACY_VERSION: u32 = 1;
const PAYLOAD_VERSION: u32 = 2;
const LEGACY_HEADER_LEN: usize = 4 + 4 + 4 + 8 + 8;
const PAYLOAD_HEADER_LEN: usize = 4 + 4 + 4 + 1 + 8 + 8;

/// Region payload discriminator. The persistence layer stores these payloads
/// without interpreting their contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PayloadKind {
    /// NBT encoded by `horizon-blockentity`.
    BlockEntities = 1,
    /// Opaque chunk-column bytes encoded by the owning consumer.
    Chunks = 2,
}

impl TryFrom<u8> for PayloadKind {
    type Error = StoreError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::BlockEntities),
            2 => Ok(Self::Chunks),
            other => Err(StoreError::Corruption(format!(
                "unsupported payload kind {other}"
            ))),
        }
    }
}

/// Opaque, checksummed payload for one region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionPayload {
    pub region: RegionId,
    pub kind: PayloadKind,
    pub bytes: Vec<u8>,
}

impl RegionPayload {
    pub fn new(region: RegionId, kind: PayloadKind, bytes: Vec<u8>) -> Self {
        Self {
            region,
            kind,
            bytes,
        }
    }
}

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
    let mut out = Vec::with_capacity(LEGACY_HEADER_LEN + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&LEGACY_VERSION.to_le_bytes());
    out.extend_from_slice(&snapshot.region.0.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&checksum(&payload).to_le_bytes());
    out.extend_from_slice(&payload);
    out
}

pub fn decode_snapshot(bytes: &[u8]) -> Result<Snapshot, StoreError> {
    let region_payload = decode_region_payload(bytes)?;
    if region_payload.kind != PayloadKind::BlockEntities {
        return Err(StoreError::Corruption(format!(
            "expected BlockEntities payload, got {:?}",
            region_payload.kind
        )));
    }
    let named = horizon_nbt::from_bytes(&region_payload.bytes)?;
    let entities = decode_region_snapshot(&named)?;
    Ok(Snapshot {
        region: region_payload.region,
        entities,
    })
}

/// Encodes a payload with the current kind-discriminated region framing.
pub fn encode_region_payload(payload: &RegionPayload) -> Vec<u8> {
    let payload_checksum = checksum_kind_payload(payload.kind, &payload.bytes);
    let mut out = Vec::with_capacity(PAYLOAD_HEADER_LEN + payload.bytes.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&PAYLOAD_VERSION.to_le_bytes());
    out.extend_from_slice(&payload.region.0.to_le_bytes());
    out.push(payload.kind as u8);
    out.extend_from_slice(&(payload.bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&payload_checksum.to_le_bytes());
    out.extend_from_slice(&payload.bytes);
    out
}

/// Validates framing and checksum without interpreting the opaque payload.
///
/// Legacy version-1 files are accepted as `BlockEntities` so existing region
/// files remain readable. New payload files include an explicit kind.
pub fn decode_region_payload(bytes: &[u8]) -> Result<RegionPayload, StoreError> {
    if bytes.len() < LEGACY_HEADER_LEN {
        return Err(StoreError::Corruption("file shorter than header".into()));
    }
    if &bytes[0..4] != MAGIC {
        return Err(StoreError::Corruption("bad magic".into()));
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes"));
    let region = RegionId(u32::from_le_bytes(
        bytes[8..12].try_into().expect("4 bytes"),
    ));
    let (kind, header_len, len_offset, checksum_offset) = match version {
        LEGACY_VERSION => (PayloadKind::BlockEntities, LEGACY_HEADER_LEN, 12, 20),
        PAYLOAD_VERSION => {
            if bytes.len() < PAYLOAD_HEADER_LEN {
                return Err(StoreError::Corruption(
                    "file shorter than payload header".into(),
                ));
            }
            (
                PayloadKind::try_from(bytes[12])?,
                PAYLOAD_HEADER_LEN,
                13,
                21,
            )
        }
        other => {
            return Err(StoreError::Corruption(format!(
                "unsupported version {other}"
            )))
        }
    };
    let raw_len = u64::from_le_bytes(
        bytes[len_offset..len_offset + 8]
            .try_into()
            .expect("validated header"),
    );
    let len = usize::try_from(raw_len)
        .map_err(|_| StoreError::Corruption("payload length overflow".into()))?;
    let expected = u64::from_le_bytes(
        bytes[checksum_offset..checksum_offset + 8]
            .try_into()
            .expect("validated header"),
    );
    let end = header_len
        .checked_add(len)
        .ok_or_else(|| StoreError::Corruption("payload length overflow".into()))?;
    let payload = bytes
        .get(header_len..end)
        .ok_or_else(|| StoreError::Corruption("truncated payload".into()))?;
    let actual_checksum = if version == LEGACY_VERSION {
        checksum(payload)
    } else {
        checksum_kind_payload(kind, payload)
    };
    if actual_checksum != expected {
        return Err(StoreError::Corruption("checksum mismatch".into()));
    }
    if bytes.len() != end {
        return Err(StoreError::Corruption("trailing bytes".into()));
    }
    Ok(RegionPayload::new(region, kind, payload.to_vec()))
}

fn checksum_kind_payload(kind: PayloadKind, bytes: &[u8]) -> u64 {
    let mut input = Vec::with_capacity(bytes.len() + 1);
    input.push(kind as u8);
    input.extend_from_slice(bytes);
    checksum(&input)
}

pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}
