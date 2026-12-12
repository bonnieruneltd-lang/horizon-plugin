use crate::player::SkinTexture;
use horizon_blockentity::ItemStack;
use horizon_core::config::PlayerHeadSettings;
use horizon_nbt::NbtTag;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerProfile {
    pub uuid: String,
    pub name: String,
    pub skin: Option<SkinTexture>,
}

/// Rolls a player-head drop. `roll_percent` is a caller-supplied 0..=99 roll so
/// the rule is deterministic and testable without a global RNG.
pub fn roll_player_head(
    cfg: &PlayerHeadSettings,
    victim: &PlayerProfile,
    killer: Option<&PlayerProfile>,
    looting_level: u8,
    roll_percent: u8,
) -> Option<ItemStack> {
    if !cfg.enabled {
        return None;
    }
    if cfg.require_killer && killer.is_none() {
        return None;
    }
    let chance = (u32::from(cfg.drop_chance_percent)
        + u32::from(cfg.looting_bonus_percent) * u32::from(looting_level))
    .min(100);
    if u32::from(roll_percent) >= chance {
        return None;
    }
    Some(build_player_head(victim, cfg.include_texture, killer))
}

/// Builds a 1.20.1 `minecraft:player_head` with the victim's skin property and
/// optional killer attribution.
pub fn build_player_head(
    victim: &PlayerProfile,
    include_texture: bool,
    killer: Option<&PlayerProfile>,
) -> ItemStack {
    let mut owner = NbtTag::empty_compound();
    owner.insert("Name", NbtTag::String(victim.name.clone()));
    if let Some(id) = uuid_to_int_array(&victim.uuid) {
        owner.insert("Id", NbtTag::IntArray(id));
    }
    if include_texture {
        if let Some(skin) = &victim.skin {
            let mut texture = NbtTag::empty_compound();
            texture.insert("Value", NbtTag::String(skin.value.clone()));
            if let Some(signature) = &skin.signature {
                texture.insert("Signature", NbtTag::String(signature.clone()));
            }
            let properties = NbtTag::compound([("textures", NbtTag::List(vec![texture]))]);
            owner.insert("Properties", properties);
        }
    }

    let mut tag = NbtTag::empty_compound();
    tag.insert("SkullOwner", owner);
    if let Some(killer) = killer {
        tag.insert("HorizonKiller", NbtTag::String(killer.uuid.clone()));
    }
    ItemStack::new(0, "minecraft:player_head", 1).with_tag(tag)
}

fn uuid_to_int_array(uuid: &str) -> Option<Vec<i32>> {
    let hex: String = uuid.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = Vec::with_capacity(4);
    for chunk in 0..4 {
        let value = u32::from_str_radix(&hex[chunk * 8..chunk * 8 + 8], 16).ok()?;
        out.push(value as i32);
    }
    Some(out)
}
