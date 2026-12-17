//! Per-connection inventory and the authoritative view of an open container.

use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::BlockPos;
use horizon_nbt::NamedTag;
use horizon_nbt::NbtTag;
use horizon_ui::ChatLine;
use horizon_ui::{
    ClickOutcome, ClickWindow, ContainerPacket, ContainerView, ContainerWindow, ItemIdentity,
    ItemIds, ItemNames, MenuType, RejectReason, SlotStack, WindowSession,
};

/// Protocol item ids used by the clean-room world fixture and click codec.
/// Unknown ids are refused; this is deliberately not a guessed fallback.
#[derive(Debug, Clone, Copy)]
pub struct ItemRegistry;

impl ItemNames for ItemRegistry {
    fn name_of(&self, item_id: i32) -> Option<&str> {
        match item_id {
            1 => Some("minecraft:stone"),
            _ => None,
        }
    }
}

impl ItemIds for ItemRegistry {
    fn id_of(&self, id: &str) -> Option<i32> {
        match id {
            "minecraft:stone" => Some(1),
            _ => None,
        }
    }
}

/// Vanilla player inventory layout: hotbar 0..=8, main 9..=35, armor
/// 36..=39, and offhand 40. The latter five slots are not shown in a chest
/// window, but remain part of the authoritative per-connection state.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerInventory {
    pub slots: Vec<Option<ItemStack>>,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self::empty()
    }
}

impl PlayerInventory {
    pub fn empty() -> Self {
        Self {
            slots: vec![None; 41],
        }
    }

    pub fn item_count(&self) -> u64 {
        self.slots
            .iter()
            .flatten()
            .map(|stack| u64::from(stack.count))
            .sum()
    }
}

/// The connection-local window state. Container writes are committed to the
/// owning region before the corresponding client packets are queued.
#[derive(Debug, Clone)]
pub struct OpenContainer {
    pub entity: BlockEntity,
    pub chunk: (i32, i32),
    pub region: horizon_core::RegionId,
    pub session: WindowSession,
    pub menu_type: MenuType,
    pub menu: ContainerWindow,
    pub cursor: Option<ItemStack>,
    /// Exact NBT currently stored by the region owner, used for optimistic
    /// compare-and-set across simultaneous connections.
    pub persisted_data: NbtTag,
}

pub struct ResolvedClick {
    pub outcome: ClickOutcome,
    pub packets: Vec<ContainerPacket>,
    pub container_changed: bool,
}

impl OpenContainer {
    pub fn can_open(entity: &BlockEntity) -> bool {
        matches!(
            entity.kind,
            BlockEntityKind::Chest
                | BlockEntityKind::TrappedChest
                | BlockEntityKind::Barrel
                | BlockEntityKind::ShulkerBox
                | BlockEntityKind::Furnace
                | BlockEntityKind::BlastFurnace
                | BlockEntityKind::Smoker
        )
    }

    pub fn new(
        entity: BlockEntity,
        region: horizon_core::RegionId,
        inventory: &PlayerInventory,
        window_id: i32,
        state_id: i32,
    ) -> Result<Self, String> {
        for stack in &entity.items {
            if ItemRegistry.id_of(&stack.id).is_none() {
                return Err(format!(
                    "no protocol item registry id for container item `{}`",
                    stack.id
                ));
            }
        }
        let menu_type = match entity.kind {
            BlockEntityKind::Furnace => MenuType::Furnace,
            BlockEntityKind::BlastFurnace => MenuType::BlastFurnace,
            BlockEntityKind::Smoker => MenuType::Smoker,
            BlockEntityKind::ShulkerBox => MenuType::ShulkerBox,
            _ => MenuType::Generic9x3,
        };
        let size = entity.capacity();
        let mut items = vec![None; size + 36];
        for stack in &entity.items {
            if let Some(slot) = items.get_mut(stack.slot as usize) {
                *slot = Some(stack.clone());
            }
        }
        // Container windows display main inventory (9..35) before hotbar (0..8).
        for (shown, actual) in (9..36).chain(0..9).enumerate() {
            items[size + shown] = inventory.slots.get(actual).cloned().flatten();
        }
        let menu = ContainerWindow::new(
            window_id,
            state_id,
            ChatLine::text("Container"),
            menu_type,
            &items,
            &ItemRegistry,
        )
        .map_err(|error| error.to_string())?;
        let chunk = (entity.pos.x.div_euclid(16), entity.pos.z.div_euclid(16));
        let persisted_data = entity.to_nbt().tag;
        Ok(Self {
            entity,
            chunk,
            region,
            session: WindowSession {
                window_id,
                state_id,
            },
            menu_type,
            menu,
            cursor: None,
            persisted_data,
        })
    }

    pub fn title_packet(&self) -> ContainerPacket {
        self.menu.open_packet()
    }

    pub fn contents_packet(&self) -> ContainerPacket {
        self.menu.contents_packet()
    }

    pub fn total_count(&self, inventory: &PlayerInventory) -> u64 {
        self.entity
            .items
            .iter()
            .map(|stack| u64::from(stack.count))
            .sum::<u64>()
            + inventory.item_count()
            + self
                .cursor
                .as_ref()
                .map_or(0, |stack| u64::from(stack.count))
    }

    /// Resolve, prebuild the UI update, and only then mutate the connection's
    /// inventory/window. The caller commits the returned container entity while
    /// holding the region owner's write lock.
    pub fn click(
        &mut self,
        click: &ClickWindow,
        inventory: &mut PlayerInventory,
    ) -> Result<ResolvedClick, String> {
        let size = self.entity.capacity();
        let mut slots = vec![None; size + 36];
        for stack in &self.entity.items {
            if let Some(slot) = slots.get_mut(stack.slot as usize) {
                *slot = Some(stack.clone());
            }
        }
        for (shown, actual) in (9..36).chain(0..9).enumerate() {
            slots[size + shown] = inventory.slots.get(actual).cloned().flatten();
        }
        let view = WindowView {
            slots: &slots,
            locked: self.entity.lock.is_some(),
        };
        let mut outcome = click.resolve(&view, &self.session);
        // State/window mismatches resolve to Resync/Closed first. For current
        // state only, the packet's carried prediction must exactly match the
        // server cursor before an Applied plan is trusted.
        if click.window_id == self.session.window_id
            && click.state_id == self.session.state_id
            && !same_stack(click.carried.as_ref(), self.cursor.as_ref())
        {
            outcome = ClickOutcome::Rejected(RejectReason::StackMismatch);
        }
        let before_count = self.total_count(inventory);
        let mut changed_entity = self.entity.clone();
        let mut changed_inventory = inventory.clone();

        if let ClickOutcome::Applied {
            changes,
            carried_after,
            ..
        } = &outcome
        {
            for change in changes {
                let index = usize::from(change.slot);
                if index < size {
                    changed_entity.remove_item(index as u8);
                    if let Some(stack) = &change.after {
                        changed_entity
                            .set_item(stack.clone())
                            .map_err(|error| error.to_string())?;
                    }
                } else {
                    let shown = index - size;
                    let actual = if shown < 27 { shown + 9 } else { shown - 27 };
                    let slot = changed_inventory
                        .slots
                        .get_mut(actual)
                        .ok_or_else(|| "player inventory slot is out of range".to_string())?;
                    *slot = change.after.clone();
                }
            }
            let next = self
                .menu
                .apply_click(&outcome, &ItemRegistry, self.cursor.as_ref())
                .map_err(|error| error.to_string())?;
            let cursor = carried_after.clone();
            let after_count = changed_entity
                .items
                .iter()
                .map(|stack| u64::from(stack.count))
                .sum::<u64>()
                + changed_inventory.item_count()
                + cursor.as_ref().map_or(0, |stack| u64::from(stack.count));
            if before_count != after_count {
                return Err(format!(
                    "item-count invariant violated: {before_count} before, {after_count} after"
                ));
            }
            let packets = next.packets;
            self.entity = changed_entity.clone();
            *inventory = changed_inventory;
            self.cursor = cursor;
            self.session.state_id = next.window.state_id();
            self.menu = next.window;
            return Ok(ResolvedClick {
                outcome,
                packets,
                container_changed: true,
            });
        }

        let update = self
            .menu
            .apply_click(&outcome, &ItemRegistry, self.cursor.as_ref())
            .map_err(|error| error.to_string())?;
        if let ClickOutcome::Resync { .. } = outcome {
            self.menu = update.window.clone();
        }
        Ok(ResolvedClick {
            outcome,
            packets: update.packets,
            container_changed: false,
        })
    }

    pub fn position(&self) -> BlockPos {
        self.entity.pos
    }
}

fn same_stack(a: Option<&SlotStack>, b: Option<&ItemStack>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.count == b.count && ItemIdentity::of_slot(a) == ItemIdentity::of_stack(b)
        }
        _ => false,
    }
}

struct WindowView<'a> {
    slots: &'a [Option<ItemStack>],
    locked: bool,
}

impl ContainerView for WindowView<'_> {
    fn size(&self) -> usize {
        self.slots.len()
    }

    fn slot(&self, index: usize) -> Option<&ItemStack> {
        self.slots.get(index).and_then(Option::as_ref)
    }

    fn accepts(&self, _index: usize, _stack: &ItemStack) -> bool {
        true
    }

    fn locked(&self) -> bool {
        self.locked
    }
}

/// Converts a typed block-entity snapshot to the opaque chunk-packet entry.
pub fn to_chunk_entity(entity: &BlockEntity) -> Result<crate::world::chunk::BlockEntity, String> {
    let data = entity.to_nbt().tag;
    let kind = i32::from(entity.kind.numeric());
    crate::world::chunk::BlockEntity::new(
        entity.pos.x.rem_euclid(16) as u8,
        entity.pos.z.rem_euclid(16) as u8,
        entity.pos.y,
        kind,
        data,
    )
    .map_err(|error| error.to_string())
}

/// Decodes a typed block entity from a chunk column's opaque NBT compound.
pub fn from_chunk_entity(entity: &crate::world::chunk::BlockEntity) -> Result<BlockEntity, String> {
    BlockEntity::from_nbt(&NamedTag::root(entity.data.clone())).map_err(|error| error.to_string())
}
