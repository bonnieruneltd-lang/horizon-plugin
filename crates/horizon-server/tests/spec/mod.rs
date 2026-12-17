//! An **independent** protocol-763 chunk reader, written from the format
//! description rather than from `horizon_server::world`.
//!
//! It shares only the `VarInt` primitive (which has its own golden table) with
//! the implementation: the paletted container, the bit packing, the section
//! split, the heightmaps and the light masks are a second implementation, so a
//! packer bug has to be reproduced here before it can pass.
//!
//! Every read asserts: this reader is only used on bytes the tests expect to be
//! valid, and a panic *is* the failure mode.

use horizon_core::wire::VarInt;

/// A payload cursor with panicking reads.
pub struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    pub fn take(&mut self, count: usize) -> &'a [u8] {
        assert!(
            self.remaining() >= count,
            "truncated: {count} bytes needed, {} available",
            self.remaining()
        );
        let slice = &self.bytes[self.pos..self.pos + count];
        self.pos += count;
        slice
    }

    pub fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    pub fn u16(&mut self) -> u16 {
        let bytes = self.take(2);
        u16::from_be_bytes([bytes[0], bytes[1]])
    }

    pub fn i16(&mut self) -> i16 {
        self.u16() as i16
    }

    pub fn i32(&mut self) -> i32 {
        let bytes = self.take(4);
        i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    pub fn i64(&mut self) -> i64 {
        let bytes = self.take(8);
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        i64::from_be_bytes(array)
    }

    pub fn bool(&mut self) -> bool {
        self.u8() != 0
    }

    pub fn var_int(&mut self) -> i32 {
        let (value, used) = VarInt::read_from(&self.bytes[self.pos..]).expect("valid VarInt");
        self.pos += used;
        value.value()
    }

    pub fn finish(&self) {
        assert_eq!(self.remaining(), 0, "trailing bytes after the payload");
    }
}

/// One paletted container, decoded from the documented layout.
pub struct Container {
    pub bits: u8,
    pub palette: Vec<u32>,
    pub values: Vec<u32>,
    pub long_count: usize,
}

impl Container {
    /// `indirect_max_bits` is 8 for block states and 3 for biomes; anything
    /// wider is the direct form.
    pub fn read(cursor: &mut Cursor<'_>, entries: usize, indirect_max_bits: u8) -> Self {
        let bits = cursor.u8();
        assert!(bits <= 15, "bits per entry {bits} above the 15-bit ceiling");
        if bits == 0 {
            let value = cursor.var_int();
            assert!(value >= 0, "negative single value");
            assert_eq!(cursor.var_int(), 0, "single-value container has no data");
            return Self {
                bits,
                palette: vec![value as u32],
                values: vec![value as u32; entries],
                long_count: 0,
            };
        }
        let mut palette = Vec::new();
        if bits <= indirect_max_bits {
            let len = cursor.var_int();
            assert!(len > 0, "empty indirect palette");
            for _ in 0..len {
                palette.push(cursor.var_int() as u32);
            }
        }
        let per_long = 64 / bits as usize;
        let long_count = cursor.var_int() as usize;
        assert_eq!(
            long_count,
            entries.div_ceil(per_long),
            "{bits} bits per entry over {entries} entries"
        );
        let data: Vec<u64> = (0..long_count).map(|_| cursor.i64() as u64).collect();
        let mask = (1u64 << bits) - 1;
        let mut values = Vec::with_capacity(entries);
        for index in 0..entries {
            let offset = (index % per_long) * bits as usize;
            let raw = ((data[index / per_long] >> offset) & mask) as u32;
            if bits <= indirect_max_bits {
                assert!(
                    (raw as usize) < palette.len(),
                    "palette index {raw} outside {} entries",
                    palette.len()
                );
                values.push(palette[raw as usize]);
            } else {
                values.push(raw);
            }
        }
        Self {
            bits,
            palette,
            values,
            long_count,
        }
    }
}

/// Unpacks `entries` fixed-width values, low bits first, no crossing.
pub fn unpack(longs: &[i64], bits: u8, entries: usize) -> Vec<u32> {
    let per_long = 64 / bits as usize;
    let mask = (1u64 << bits) - 1;
    (0..entries)
        .map(|index| {
            let offset = (index % per_long) * bits as usize;
            ((longs[index / per_long] as u64 >> offset) & mask) as u32
        })
        .collect()
}

/// One decoded block section.
pub struct Section {
    pub non_air: u16,
    pub states: Container,
    pub biomes: Container,
}

/// The light fields of a chunk payload.
pub struct Light {
    pub trust_edges: bool,
    pub sky_mask: Vec<bool>,
    pub block_mask: Vec<bool>,
    pub empty_sky_mask: Vec<bool>,
    pub empty_block_mask: Vec<bool>,
    pub sky: Vec<Option<Vec<u8>>>,
    pub block: Vec<Option<Vec<u8>>>,
}

/// A decoded `Chunk Data and Update Light` payload.
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    pub heightmaps: Vec<(&'static str, Vec<u32>)>,
    pub sections: Vec<Section>,
    pub block_entities: Vec<(u8, i16, i32)>,
    pub light: Light,
}

/// Heightmap keys in the order the NBT compound sorts them.
pub const HEIGHTMAP_KEYS: [&str; 4] = [
    "MOTION_BLOCKING",
    "MOTION_BLOCKING_NO_LEAVES",
    "OCEAN_FLOOR",
    "WORLD_SURFACE",
];

/// Bytes of one light section array.
pub const LIGHT_ARRAY: usize = 2048;

/// Parses a whole payload. `heightmap_bits` is `ceil(log2(height + 1))` for the
/// column's height, which the client takes from its dimension.
pub fn chunk(payload: &[u8], expected_id: i32, heightmap_bits: u8) -> Chunk {
    let mut cursor = Cursor::new(payload);
    assert_eq!(cursor.var_int(), expected_id, "packet id");
    let x = cursor.i32();
    let z = cursor.i32();

    let mut nbt_cursor = std::io::Cursor::new(&payload[cursor.position()..]);
    let named = horizon_nbt::read_named(&mut nbt_cursor).expect("heightmaps NBT");
    cursor.take(nbt_cursor.position() as usize);
    assert_eq!(named.name, "", "heightmaps root tag is unnamed");
    let mut heightmaps = Vec::new();
    for key in HEIGHTMAP_KEYS {
        let longs = match named.tag.get(key) {
            Some(horizon_nbt::NbtTag::LongArray(longs)) => longs.clone(),
            other => panic!("{key} is not a long array: {other:?}"),
        };
        let expected_longs = 256usize.div_ceil(64 / heightmap_bits as usize);
        assert_eq!(longs.len(), expected_longs, "{key} long count");
        heightmaps.push((key, unpack(&longs, heightmap_bits, 256)));
    }

    let size = cursor.var_int() as usize;
    let mut data = Cursor::new(cursor.take(size));
    let mut sections = Vec::new();
    while data.remaining() > 0 {
        let non_air = data.u16();
        let states = Container::read(&mut data, 4096, 8);
        let biomes = Container::read(&mut data, 64, 3);
        sections.push(Section {
            non_air,
            states,
            biomes,
        });
    }

    let count = cursor.var_int() as usize;
    let mut block_entities = Vec::with_capacity(count);
    for _ in 0..count {
        let packed_xz = cursor.u8();
        let y = cursor.i16();
        let kind = cursor.var_int();
        let mut entity_nbt = std::io::Cursor::new(&payload[cursor.position()..]);
        horizon_nbt::read_named(&mut entity_nbt).expect("block entity NBT");
        cursor.take(entity_nbt.position() as usize);
        block_entities.push((packed_xz, y, kind));
    }

    let light_sections = sections.len() + 2;
    let trust_edges = cursor.bool();
    let sky_mask = mask(&mut cursor, light_sections);
    let block_mask = mask(&mut cursor, light_sections);
    let empty_sky_mask = mask(&mut cursor, light_sections);
    let empty_block_mask = mask(&mut cursor, light_sections);
    let sky = arrays(&mut cursor, &sky_mask);
    let block = arrays(&mut cursor, &block_mask);
    cursor.finish();

    Chunk {
        x,
        z,
        heightmaps,
        sections,
        block_entities,
        light: Light {
            trust_edges,
            sky_mask,
            block_mask,
            empty_sky_mask,
            empty_block_mask,
            sky,
            block,
        },
    }
}

fn mask(cursor: &mut Cursor<'_>, sections: usize) -> Vec<bool> {
    let longs = cursor.var_int() as usize;
    assert!(
        longs <= sections.div_ceil(64),
        "{longs} mask longs for {sections} light sections"
    );
    let data: Vec<u64> = (0..longs).map(|_| cursor.i64() as u64).collect();
    (0..sections)
        .map(|index| {
            data.get(index / 64)
                .is_some_and(|long| long & (1u64 << (index % 64)) != 0)
        })
        .collect()
}

fn arrays(cursor: &mut Cursor<'_>, mask: &[bool]) -> Vec<Option<Vec<u8>>> {
    let count = cursor.var_int() as usize;
    assert_eq!(
        count,
        mask.iter().filter(|present| **present).count(),
        "array count matches the mask"
    );
    let mut arrays = Vec::with_capacity(mask.len());
    for present in mask {
        if *present {
            assert_eq!(cursor.var_int() as usize, LIGHT_ARRAY, "light array length");
            arrays.push(Some(cursor.take(LIGHT_ARRAY).to_vec()));
        } else {
            arrays.push(None);
        }
    }
    arrays
}
