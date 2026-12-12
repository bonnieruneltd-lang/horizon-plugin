mod common;

use common::*;
use horizon_blockentity::ItemStack;
use horizon_core::config::ItemActivator;
use horizon_customitems::{CustomItemEngine, ItemError, RecordingSink};
use horizon_nbt::NbtTag;

#[test]
fn created_item_carries_id_model_display_state_and_variables() {
    let engine = engine();
    let item = engine.create("horizon:magic_wand").unwrap();
    assert_eq!(item.id, "minecraft:carrot_on_a_stick");
    assert_eq!(
        item.tag.as_ref().unwrap().get_i32("CustomModelData"),
        Some(1001)
    );
    let display_tag = item.tag.as_ref().unwrap().get("display").cloned().unwrap();
    let display = display_tag.get_str("Name").unwrap();
    assert!(display.contains("\"text\":\"M\""), "{display}");
    assert!(display.contains("\"color\":\"#55ffff\""), "{display}");
    assert!(display.contains("\"color\":\"#5555ff\""), "{display}");

    let (id, definition) = engine.identify(&item).expect("identify");
    assert_eq!(id, "horizon:magic_wand");
    assert_eq!(definition.base_item, "minecraft:carrot_on_a_stick");

    let state = engine.read_state(&item).unwrap();
    assert_eq!(state.charges, 3);
    assert_eq!(state.cooldown_until, 0);
    assert_eq!(
        engine.variable(&item, "mana").unwrap(),
        Some(10),
        "definition default variable"
    );
}

#[test]
fn activation_consumes_charges_applies_ability_and_cooldown() {
    let engine = engine();
    let mut item = engine.create("horizon:magic_wand").unwrap();
    engine.set_variable(&mut item, "mana", 25).unwrap();
    let mut sink = RecordingSink::default();

    let activation = engine
        .activate(
            &mut item,
            ItemActivator::RightClick,
            100,
            "alice",
            &mut sink,
        )
        .unwrap();
    assert_eq!(activation.ability, "heal");
    assert_eq!(activation.power, 5);
    assert_eq!(activation.charges_left, 2);
    assert_eq!(activation.cooldown_until, 120);
    assert_eq!(sink.invocations.len(), 1);
    assert_eq!(sink.invocations[0].player, "alice");
    assert_eq!(sink.invocations[0].variables["mana"], 25);

    let error = engine
        .activate(
            &mut item,
            ItemActivator::RightClick,
            110,
            "alice",
            &mut sink,
        )
        .unwrap_err();
    assert!(matches!(error, ItemError::Cooldown { until: 120 }));
    assert_eq!(sink.invocations.len(), 1, "cooldown prevents the ability");

    engine
        .activate(
            &mut item,
            ItemActivator::RightClick,
            120,
            "alice",
            &mut sink,
        )
        .unwrap();
    engine
        .activate(
            &mut item,
            ItemActivator::RightClick,
            140,
            "alice",
            &mut sink,
        )
        .unwrap();
    assert_eq!(engine.read_state(&item).unwrap().charges, 0);
    assert!(matches!(
        engine.activate(
            &mut item,
            ItemActivator::RightClick,
            200,
            "alice",
            &mut sink
        ),
        Err(ItemError::NoCharges)
    ));

    engine.recharge(&mut item, 2).unwrap();
    assert_eq!(engine.read_state(&item).unwrap().charges, 2);
}

#[test]
fn wrong_activator_failed_ability_and_state_preservation() {
    let engine = engine();
    let mut item = engine.create("horizon:magic_wand").unwrap();
    let mut sink = RecordingSink::default();

    let error = engine
        .activate(&mut item, ItemActivator::LeftClick, 0, "alice", &mut sink)
        .unwrap_err();
    assert!(matches!(
        error,
        ItemError::WrongActivator {
            expected: ItemActivator::RightClick,
            actual: ItemActivator::LeftClick
        }
    ));

    sink.fail_with = Some("no mana".into());
    let error = engine
        .activate(&mut item, ItemActivator::RightClick, 0, "alice", &mut sink)
        .unwrap_err();
    assert!(matches!(error, ItemError::Ability(message) if message == "no mana"));
    assert_eq!(engine.read_state(&item).unwrap().charges, 3);
    assert_eq!(engine.read_state(&item).unwrap().cooldown_until, 0);

    // Unknown custom_data fields survive activation untouched.
    sink.fail_with = None;
    item.tag
        .as_mut()
        .unwrap()
        .get_mut("custom_data")
        .unwrap()
        .insert("other_plugin".to_string(), NbtTag::Long(7));
    engine
        .activate(&mut item, ItemActivator::RightClick, 0, "alice", &mut sink)
        .unwrap();
    let custom = item
        .tag
        .as_ref()
        .unwrap()
        .get("custom_data")
        .cloned()
        .unwrap();
    assert_eq!(custom.get_i64("other_plugin"), Some(7));
}

#[test]
fn non_custom_unknown_and_disabled_items_are_rejected() {
    let engine = engine();
    let plain = ItemStack::new(0, "minecraft:carrot_on_a_stick", 1);
    assert!(matches!(
        engine.read_state(&plain),
        Err(ItemError::NotCustom)
    ));

    let mut unknown = ItemStack::new(0, "minecraft:stick", 1);
    unknown.tag = Some(NbtTag::compound([(
        "custom_data",
        NbtTag::compound([("horizon:id", NbtTag::String("horizon:missing".into()))]),
    )]));
    assert!(matches!(
        engine.read_state(&unknown),
        Err(ItemError::UnknownItem(_))
    ));

    let mut disabled = items();
    disabled.enabled = false;
    let disabled_engine = CustomItemEngine::new(disabled);
    assert!(matches!(
        disabled_engine.create("horizon:magic_wand"),
        Err(ItemError::Disabled)
    ));
}
