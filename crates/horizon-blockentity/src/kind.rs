use crate::error::BeError;

/// Stable numeric type ids. These are persisted in Horizon save files and
/// never renumbered: append new kinds, never reorder. `1..=15` are 1.20.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum BlockEntityKind {
    Chest = 1,
    TrappedChest = 2,
    Barrel = 3,
    ShulkerBox = 4,
    Furnace = 5,
    BlastFurnace = 6,
    Smoker = 7,
    Hopper = 8,
    Dropper = 9,
    Dispenser = 10,
    BrewingStand = 11,
    Beacon = 12,
    Sign = 13,
    Jukebox = 14,
    Campfire = 15,
}

impl BlockEntityKind {
    pub const ALL: [BlockEntityKind; 15] = [
        BlockEntityKind::Chest,
        BlockEntityKind::TrappedChest,
        BlockEntityKind::Barrel,
        BlockEntityKind::ShulkerBox,
        BlockEntityKind::Furnace,
        BlockEntityKind::BlastFurnace,
        BlockEntityKind::Smoker,
        BlockEntityKind::Hopper,
        BlockEntityKind::Dropper,
        BlockEntityKind::Dispenser,
        BlockEntityKind::BrewingStand,
        BlockEntityKind::Beacon,
        BlockEntityKind::Sign,
        BlockEntityKind::Jukebox,
        BlockEntityKind::Campfire,
    ];

    pub const fn numeric(self) -> u16 {
        self as u16
    }

    pub const fn nbt_id(self) -> &'static str {
        match self {
            BlockEntityKind::Chest => "minecraft:chest",
            BlockEntityKind::TrappedChest => "minecraft:trapped_chest",
            BlockEntityKind::Barrel => "minecraft:barrel",
            BlockEntityKind::ShulkerBox => "minecraft:shulker_box",
            BlockEntityKind::Furnace => "minecraft:furnace",
            BlockEntityKind::BlastFurnace => "minecraft:blast_furnace",
            BlockEntityKind::Smoker => "minecraft:smoker",
            BlockEntityKind::Hopper => "minecraft:hopper",
            BlockEntityKind::Dropper => "minecraft:dropper",
            BlockEntityKind::Dispenser => "minecraft:dispenser",
            BlockEntityKind::BrewingStand => "minecraft:brewing_stand",
            BlockEntityKind::Beacon => "minecraft:beacon",
            BlockEntityKind::Sign => "minecraft:sign",
            BlockEntityKind::Jukebox => "minecraft:jukebox",
            BlockEntityKind::Campfire => "minecraft:campfire",
        }
    }

    /// Slots addressable through the `Items` list. Beacon's payment slot and
    /// the brewing stand's five slots are included.
    pub const fn slot_count(self) -> usize {
        match self {
            BlockEntityKind::Chest | BlockEntityKind::TrappedChest | BlockEntityKind::Barrel => 27,
            BlockEntityKind::ShulkerBox => 27,
            BlockEntityKind::Furnace | BlockEntityKind::BlastFurnace | BlockEntityKind::Smoker => 3,
            BlockEntityKind::Hopper => 5,
            BlockEntityKind::Dropper | BlockEntityKind::Dispenser => 9,
            BlockEntityKind::BrewingStand => 5,
            BlockEntityKind::Beacon => 1,
            BlockEntityKind::Jukebox => 1,
            BlockEntityKind::Campfire => 4,
            BlockEntityKind::Sign => 0,
        }
    }

    pub const fn has_items(self) -> bool {
        self.slot_count() > 0
    }

    pub const fn is_furnace(self) -> bool {
        matches!(
            self,
            BlockEntityKind::Furnace | BlockEntityKind::BlastFurnace | BlockEntityKind::Smoker
        )
    }

    /// Chests form double chests with a neighbouring chest of the same kind.
    pub const fn is_chest(self) -> bool {
        matches!(self, BlockEntityKind::Chest | BlockEntityKind::TrappedChest)
    }

    pub const fn is_shulker(self) -> bool {
        matches!(self, BlockEntityKind::ShulkerBox)
    }

    pub fn from_numeric(id: u16) -> Result<Self, BeError> {
        BlockEntityKind::ALL
            .into_iter()
            .find(|kind| kind.numeric() == id)
            .ok_or(BeError::UnknownNumericId(id))
    }

    pub fn from_nbt_id(id: &str) -> Result<Self, BeError> {
        // Accept both namespaced and bare ids, as found in world saves.
        let bare = id.strip_prefix("minecraft:").unwrap_or(id);
        BlockEntityKind::ALL
            .into_iter()
            .find(|kind| kind.nbt_id().strip_prefix("minecraft:") == Some(bare))
            .ok_or_else(|| BeError::UnknownBlockEntityId(id.to_string()))
    }
}
