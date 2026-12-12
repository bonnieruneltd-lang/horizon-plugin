use horizon_core::config::{ObfuscationMode, OreObfuscationSettings};
use horizon_core::BlockPos;
use std::collections::{BTreeMap, HashMap, HashSet};

const AIR_BLOCKS: [&str; 3] = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"];

pub trait ChunkWorld {
    fn block(&self, pos: BlockPos) -> Option<&str>;
    fn light(&self, pos: BlockPos) -> u8;
}

#[derive(Debug, Clone, Default)]
pub struct TestChunkWorld {
    blocks: BTreeMap<BlockPos, String>,
    light: BTreeMap<BlockPos, u8>,
}

impl TestChunkWorld {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_block(&mut self, pos: BlockPos, id: impl Into<String>) {
        self.blocks.insert(pos, id.into());
    }

    pub fn set_light(&mut self, pos: BlockPos, light: u8) {
        self.light.insert(pos, light);
    }

    pub fn block_at(&self, pos: BlockPos) -> Option<&str> {
        self.blocks.get(&pos).map(String::as_str)
    }
}

impl ChunkWorld for TestChunkWorld {
    fn block(&self, pos: BlockPos) -> Option<&str> {
        self.blocks.get(&pos).map(String::as_str)
    }

    fn light(&self, pos: BlockPos) -> u8 {
        self.light.get(&pos).copied().unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedSection {
    pub origin: BlockPos,
    pub palette: Vec<String>,
    pub indices: Vec<u16>,
    pub obfuscated: u32,
    pub non_air: u32,
}

impl EncodedSection {
    /// Packet-like bytes: palette length/strings then 4096 little-endian
    /// palette indices. Determinism is covered by the parity tests.
    pub fn packet_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(self.palette.len() as u32).to_le_bytes());
        for block in &self.palette {
            out.extend_from_slice(&(block.len() as u16).to_le_bytes());
            out.extend_from_slice(block.as_bytes());
        }
        for index in &self.indices {
            out.extend_from_slice(&index.to_le_bytes());
        }
        out
    }
}

/// Encodes one 16x16x16 section for the wire without touching world blocks.
/// Hidden ores are replaced with the configured fake palette using a
/// deterministic position hash (Paper-style anti-xray obfuscation).
pub fn encode_section(
    world: &impl ChunkWorld,
    origin: BlockPos,
    settings: &OreObfuscationSettings,
) -> EncodedSection {
    let mut palette: Vec<String> = vec!["minecraft:air".to_string()];
    let mut palette_index: HashMap<String, u16> = HashMap::new();
    palette_index.insert("minecraft:air".to_string(), 0);
    let hidden: HashSet<&str> = settings.hidden_blocks.iter().map(String::as_str).collect();
    let mut indices = Vec::with_capacity(4096);
    let mut obfuscated = 0u32;
    let mut non_air = 0u32;

    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                let pos = origin.offset_by(x, y, z);
                let original = world.block(pos).unwrap_or("minecraft:air");
                let mut id = original;
                if settings.enabled
                    && hidden.contains(original)
                    && should_hide(world, pos, settings)
                {
                    id = replacement(settings, pos);
                    obfuscated += 1;
                }
                let index = if let Some(index) = palette_index.get(id) {
                    *index
                } else {
                    let index = palette.len() as u16;
                    palette.push(id.to_string());
                    palette_index.insert(id.to_string(), index);
                    index
                };
                indices.push(index);
                if !is_air(id) {
                    non_air += 1;
                }
            }
        }
    }

    EncodedSection {
        origin,
        palette,
        indices,
        obfuscated,
        non_air,
    }
}

fn should_hide(world: &impl ChunkWorld, pos: BlockPos, settings: &OreObfuscationSettings) -> bool {
    match settings.mode {
        ObfuscationMode::Cave => !is_exposed(world, pos, settings.cave_radius),
        ObfuscationMode::Light => world.light(pos) < settings.light_threshold,
    }
}

fn is_exposed(world: &impl ChunkWorld, pos: BlockPos, radius: u8) -> bool {
    let radius = i32::from(radius);
    if radius == 0 {
        return [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ]
        .into_iter()
        .any(|(dx, dy, dz)| world.block(pos.offset_by(dx, dy, dz)).map_or(true, is_air));
    }
    for dy in -radius..=radius {
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if dx == 0 && dy == 0 && dz == 0 {
                    continue;
                }
                if world.block(pos.offset_by(dx, dy, dz)).map_or(true, is_air) {
                    return true;
                }
            }
        }
    }
    false
}

fn replacement(settings: &OreObfuscationSettings, pos: BlockPos) -> &str {
    let len = settings.replacements.len();
    if len == 0 {
        return "minecraft:stone";
    }
    let index = (hash(settings.seed, pos) % len as u64) as usize;
    &settings.replacements[index]
}

fn hash(seed: u64, pos: BlockPos) -> u64 {
    let mut value = seed
        ^ (pos.x as u32 as u64).rotate_left(17)
        ^ (pos.y as u32 as u64).rotate_left(31)
        ^ (pos.z as u32 as u64).rotate_left(47);
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

fn is_air(id: &str) -> bool {
    AIR_BLOCKS.contains(&id)
}
