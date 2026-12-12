//! Custom-item presentation: engine state, plain fallbacks, menu safety and
//! pack-path pinning.

mod common;

use common::*;
use horizon_blockentity::ItemStack;
use horizon_core::config::{CustomItemSettings, CustomItemsSettings, ItemActivator};
use horizon_customitems::{CustomItemEngine, RecordingSink, ResourcePackBuilder};
use horizon_ui::{CustomItemView, CustomItemViewError};
use std::collections::BTreeMap;

fn definition() -> CustomItemSettings {
    CustomItemSettings {
        base_item: "minecraft:diamond_sword".to_string(),
        custom_model_data: 7,
        display_name: "<gold>Ruby Blade</gold>".to_string(),
        max_charges: 5,
        cooldown_ticks: 40,
        activator: ItemActivator::RightClick,
        ability: "smite".to_string(),
        power: 3,
        radius: 2,
        variables: BTreeMap::from([("tier".to_string(), 2), ("cost".to_string(), 1)]),
    }
}

fn settings() -> CustomItemsSettings {
    let mut definitions = BTreeMap::new();
    definitions.insert("ruby_blade".to_string(), definition());
    CustomItemsSettings {
        enabled: true,
        default_max_charges: 1,
        default_cooldown_ticks: 20,
        definitions,
    }
}

fn engine() -> CustomItemEngine {
    CustomItemEngine::new(settings())
}

#[test]
fn custom_item_view_matches_engine_state() {
    let engine = engine();
    let item = engine
        .create_with_charges("ruby_blade", Some(2))
        .expect("create");
    let view = CustomItemView::from_engine(&engine, &item, 100).expect("view");

    assert_eq!(view.id, "ruby_blade");
    assert_eq!(view.base_item, "minecraft:diamond_sword");
    assert_eq!(view.custom_model_data, 7);
    assert_eq!(view.name.plain, "Ruby Blade");
    assert!(
        view.name.json.contains("\"color\":\"gold\""),
        "{}",
        view.name.json
    );
    assert_eq!(view.charges, 2);
    assert_eq!(view.max_charges, 5);
    assert_eq!(view.charge_percent(), 40);
    assert_eq!(view.uses, 0);
    assert_eq!(view.cooldown_until, 0);
    assert_eq!(view.cooldown_remaining_ticks, 0);
    assert!(view.is_ready());
    assert_eq!(
        view.nbt_hash,
        horizon_ui::identity_hash(&item.id, item.tag.as_ref())
    );
    assert_eq!(
        view.model_selector(),
        "minecraft:diamond_sword#custom_model_data=7"
    );
    assert_eq!(
        view.model_path,
        "assets/horizon/models/item/ruby_blade.json"
    );
    assert_eq!(
        view.texture_path,
        "assets/horizon/textures/item/ruby_blade.png"
    );
}

#[test]
fn activation_updates_charges_uses_and_cooldown() {
    let engine = engine();
    let mut item = engine.create("ruby_blade").expect("create");
    let mut sink = RecordingSink::default();
    let activation = engine
        .activate(
            &mut item,
            ItemActivator::RightClick,
            100,
            "alice",
            &mut sink,
        )
        .expect("activate");
    assert_eq!(activation.charges_left, 4);
    assert_eq!(activation.cooldown_until, 140);

    let during = CustomItemView::from_engine(&engine, &item, 120).expect("view");
    assert_eq!(during.charges, 4);
    assert_eq!(during.uses, 1);
    assert_eq!(during.cooldown_until, 140);
    assert_eq!(during.cooldown_remaining_ticks, 20);
    assert_eq!(during.cooldown_remaining_seconds, 1);
    assert!(!during.is_ready());
    let status = during.status_line();
    assert!(
        status
            .to_plain()
            .contains("Ruby Blade 4/5 charges - cooldown 1.0s"),
        "{}",
        status.to_plain()
    );
    assert!(!status.encode_payload().is_empty());

    let ready = CustomItemView::from_engine(&engine, &item, 140).expect("view");
    assert!(ready.is_ready());
    assert_eq!(ready.cooldown_remaining_seconds, 0);
    assert!(ready.status_line().to_plain().contains("ready"));
}

#[test]
fn variables_overlay_state_on_definition_defaults() {
    let engine = engine();
    let mut item = engine.create("ruby_blade").expect("create");
    engine.set_variable(&mut item, "tier", 9).expect("set");
    let view = CustomItemView::from_engine(&engine, &item, 0).expect("view");
    assert_eq!(view.variables.get("tier"), Some(&9));
    assert_eq!(view.variables.get("cost"), Some(&1));
    assert!(view.to_plain().contains("cost=1, tier=9"));
}

#[test]
fn invalid_display_names_fall_back_to_literal_text() {
    let mut broken = definition();
    broken.display_name = "<not_a_tag>".to_string();
    let item = engine().create("ruby_blade").expect("create");
    let view = CustomItemView::from_definition(
        "ruby_blade",
        &broken,
        &horizon_customitems::ItemState::new(5),
        &item,
        0,
    );
    assert_eq!(view.name.plain, "<not_a_tag>");
    assert!(!view.name.has_interaction_event());
    assert!(!view.name.json.contains("\"color\""), "{}", view.name.json);
    assert!(!view.to_plain().is_empty());
}

#[test]
fn non_custom_items_and_mismatched_stacks_are_refused() {
    let engine = engine();
    let plain = ItemStack::new(0, "minecraft:diamond_sword", 1);
    assert_eq!(
        CustomItemView::from_engine(&engine, &plain, 0).unwrap_err(),
        CustomItemViewError::NotCustom
    );

    let a = engine
        .create_with_charges("ruby_blade", Some(2))
        .expect("a");
    let b = engine
        .create_with_charges("ruby_blade", Some(4))
        .expect("b");
    let view = CustomItemView::from_engine(&engine, &a, 0).expect("view");
    assert_eq!(
        view.menu_slot(0, &b, 1).unwrap_err(),
        CustomItemViewError::StackMismatch
    );

    let slot = view.menu_slot(3, &a, 743).expect("slot");
    assert_eq!(slot.slot, 3);
    assert_eq!(slot.id, "minecraft:diamond_sword");
    assert_eq!(slot.item_id, 743);
    assert_eq!(slot.count, 1);
    assert_eq!(slot.nbt_hash, view.nbt_hash);
    assert!(slot.custom_name.is_some());
}

#[test]
fn presenting_a_custom_item_never_mutates_it() {
    let engine = engine();
    let item = engine
        .create_with_charges("ruby_blade", Some(3))
        .expect("item");
    let snapshot = item.clone();
    let view = CustomItemView::from_engine(&engine, &item, 50).expect("view");
    let _ = view.status_line().encode_payload();
    let _ = view.menu_slot(0, &item, 1).expect("slot");
    let _ = view.to_plain();
    assert_eq!(item, snapshot);
}

#[test]
fn plain_view_carries_every_presented_field() {
    let engine = engine();
    let item = engine
        .create_with_charges("ruby_blade", Some(1))
        .expect("item");
    let view = CustomItemView::from_engine(&engine, &item, 0).expect("view");
    let plain = view.to_plain();
    for expected in [
        "ruby_blade",
        "Ruby Blade",
        "minecraft:diamond_sword",
        "custom_model_data 7",
        "charges 1/5 (20%)",
        "uses 0",
        "model assets/horizon/models/item/ruby_blade.json",
        "texture assets/horizon/textures/item/ruby_blade.png",
    ] {
        assert!(plain.contains(expected), "missing {expected:?} in {plain}");
    }
}

#[test]
fn menu_slot_preserves_an_in_world_rename() {
    let engine = engine();
    let mut item = engine
        .create_with_charges("ruby_blade", Some(2))
        .expect("item");
    item = item.with_custom_name("{\"text\":\"My Sword\"}");
    let view = CustomItemView::from_engine(&engine, &item, 0).expect("view");
    // The view keeps the configured name for feedback text...
    assert_eq!(view.name.plain, "Ruby Blade");
    // ...but the menu slot carries the stack's real name, so the menu cannot lie.
    let slot = view.menu_slot(0, &item, 1).expect("slot");
    assert_eq!(slot.custom_name.as_deref(), Some("{\"text\":\"My Sword\"}"));
}

#[test]
fn presented_pack_paths_match_the_pack_builder() {
    let engine = engine();
    let item = engine.create("ruby_blade").expect("item");
    let view = CustomItemView::from_engine(&engine, &item, 0).expect("view");

    let mut builder = ResourcePackBuilder::new(pack_settings(true), settings());
    builder.build();
    let entries = builder.entries();
    assert!(
        entries.contains_key(&view.model_path),
        "pack is missing {}",
        view.model_path
    );
    assert!(
        entries.contains_key(&view.texture_path),
        "pack is missing {}",
        view.texture_path
    );
    // The override that selects this model lives on the base item.
    assert!(entries.contains_key("assets/minecraft/models/item/diamond_sword.json"));
    assert!(entries.contains_key("pack.mcmeta"));
}
