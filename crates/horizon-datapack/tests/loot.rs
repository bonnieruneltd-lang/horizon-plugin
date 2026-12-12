use horizon_datapack::{LootRng, LootTable, LootTableType, ResourceLocation, RollContext};
use serde_json::json;

fn table(value: serde_json::Value) -> LootTable {
    LootTable::parse(ResourceLocation::parse("demo:chests/test").unwrap(), &value).unwrap()
}

#[test]
fn item_entries_apply_count_nbt_name_and_conditions() {
    let value = json!({
        "type": "minecraft:chest",
        "pools": [{
            "rolls": 1,
            "entries": [{
                "type": "minecraft:item",
                "name": "minecraft:diamond",
                "functions": [
                    { "function": "minecraft:set_count", "count": { "min": 2, "max": 2 } },
                    { "function": "minecraft:set_nbt", "tag": "{custom:1}" },
                    { "function": "minecraft:set_name", "name": "Loot Diamond" }
                ],
                "conditions": [{ "condition": "minecraft:killed_by_player" }]
            }]
        }]
    });
    let table = table(value);
    assert_eq!(table.table_type, LootTableType::Chest);

    let mut rng = LootRng::new(7);
    let empty = table.roll(&RollContext::default(), &mut rng);
    assert!(empty.is_empty(), "condition not met");

    let mut rng = LootRng::new(7);
    let drops = table.roll(
        &RollContext {
            killed_by_player: true,
            ..RollContext::default()
        },
        &mut rng,
    );
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].name, "minecraft:diamond");
    assert_eq!(drops[0].count, 2);
    assert_eq!(drops[0].nbt.as_deref(), Some("{custom:1}"));
    assert_eq!(drops[0].display_name.as_deref(), Some("Loot Diamond"));
}

#[test]
fn weighted_entries_and_alternatives_groups_sequences_work() {
    let table = table(json!({
        "pools": [
            {
                "rolls": 20,
                "entries": [
                    { "type": "minecraft:item", "name": "common", "weight": 9 },
                    { "type": "minecraft:item", "name": "rare", "weight": 1 }
                ]
            },
            {
                "rolls": 2,
                "entries": [{
                    "type": "minecraft:alternatives",
                    "children": [
                        { "type": "minecraft:item", "name": "first" },
                        { "type": "minecraft:item", "name": "second" }
                    ]
                }]
            },
            {
                "rolls": 1,
                "entries": [{
                    "type": "minecraft:group",
                    "children": [
                        { "type": "minecraft:item", "name": "group_a" },
                        { "type": "minecraft:item", "name": "group_b" }
                    ]
                }]
            },
            {
                "rolls": 1,
                "entries": [{
                    "type": "minecraft:sequence",
                    "children": [
                        { "type": "minecraft:item", "name": "seq_a" },
                        { "type": "minecraft:item", "name": "seq_b" }
                    ]
                }]
            }
        ]
    }));
    let mut rng = LootRng::new(42);
    let drops = table.roll(&RollContext::default(), &mut rng);
    let names: Vec<&str> = drops.iter().map(|drop| drop.name.as_str()).collect();
    assert_eq!(
        names.iter().filter(|name| **name == "common").count()
            + names.iter().filter(|name| **name == "rare").count(),
        20
    );
    assert_eq!(
        names.iter().filter(|name| **name == "first").count(),
        2,
        "alternatives stop after success"
    );
    assert!(names.contains(&"group_a") && names.contains(&"group_b"));
    assert!(names.contains(&"seq_a") && names.contains(&"seq_b"));
    assert!(!names.contains(&"second"));
}

#[test]
fn looting_enchant_and_rng_are_deterministic() {
    let table = table(json!({
        "pools": [{
            "rolls": 1,
            "entries": [{
                "type": "minecraft:item",
                "name": "minecraft:coal",
                "functions": [{ "function": "minecraft:looting_enchant", "limit": 2 }]
            }]
        }]
    }));
    let context = RollContext {
        looting: 5,
        ..RollContext::default()
    };
    let mut first_rng = LootRng::new(99);
    let first = table.roll(&context, &mut first_rng);
    let mut second_rng = LootRng::new(99);
    let second = table.roll(&context, &mut second_rng);
    assert_eq!(first, second);
    assert!((1..=11).contains(&first[0].count));
}

#[test]
fn unsupported_nodes_are_kept_as_warnings_instead_of_failing_load() {
    let table = table(json!({
        "pools": [{
            "rolls": 1,
            "entries": [{ "type": "minecraft:custom_thing", "weight": 1 }],
            "conditions": [{ "condition": "minecraft:custom_condition" }]
        }]
    }));
    assert!(table
        .warnings
        .iter()
        .any(|warning| warning.contains("custom_thing")));
    assert!(table
        .warnings
        .iter()
        .any(|warning| warning.contains("custom_condition")));
    let mut rng = LootRng::new(1);
    assert!(table.roll(&RollContext::default(), &mut rng).is_empty());
}

#[test]
fn malformed_tables_are_rejected() {
    assert!(LootTable::parse(
        ResourceLocation::parse("demo:bad").unwrap(),
        &json!({ "pools": "nope" })
    )
    .is_err());
    assert!(LootTable::parse(
        ResourceLocation::parse("demo:bad").unwrap(),
        &json!({ "pools": [{ "entries": [{ "type": "minecraft:item" }] }] })
    )
    .is_err());
}
