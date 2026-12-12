use horizon_datapack::{Advancement, AdvancementManager, ResourceLocation};
use serde_json::json;

fn advancement(value: serde_json::Value) -> Advancement {
    Advancement::parse(ResourceLocation::parse("demo:story/root").unwrap(), &value).unwrap()
}

#[test]
fn default_requirements_need_every_criterion() {
    let advancement = advancement(json!({
        "display": { "title": "Root" },
        "criteria": {
            "a": { "trigger": "minecraft:inventory_changed" },
            "b": { "trigger": "minecraft:location" }
        }
    }));
    assert_eq!(advancement.requirements, vec![vec!["a"], vec!["b"]]);
    let mut manager = AdvancementManager::new(
        [(advancement.id.clone(), advancement)]
            .into_iter()
            .collect(),
    );
    let id = ResourceLocation::parse("demo:story/root").unwrap();
    let first = manager.trigger("alice", &id, "a").unwrap();
    assert!(first.criterion_new);
    assert!(!first.advancement_completed);
    assert!(!manager.completed("alice", &id));
    let second = manager.trigger("alice", &id, "b").unwrap();
    assert!(second.advancement_completed);
    assert!(manager.completed("alice", &id));
    let repeat = manager.trigger("alice", &id, "b").unwrap();
    assert!(!repeat.criterion_new);
    assert!(!repeat.advancement_completed);
}

#[test]
fn requirement_rows_are_or_groups_combined_with_and() {
    let advancement = advancement(json!({
        "criteria": {
            "a": { "trigger": "minecraft:test" },
            "b": { "trigger": "minecraft:test" },
            "c": { "trigger": "minecraft:test" }
        },
        "requirements": [["a", "b"], ["c"]]
    }));
    let id = advancement.id.clone();
    let mut manager = AdvancementManager::new(
        [(advancement.id.clone(), advancement)]
            .into_iter()
            .collect(),
    );
    manager.trigger("bob", &id, "a").unwrap();
    assert!(!manager.completed("bob", &id));
    manager.trigger("bob", &id, "c").unwrap();
    assert!(manager.completed("bob", &id), "a OR b plus c");
}

#[test]
fn trigger_events_grant_all_matching_criteria_and_parents_parse() {
    let advancement = advancement(json!({
        "parent": "demo:story/parent",
        "criteria": {
            "one": { "trigger": "minecraft:impossible" },
            "two": { "trigger": "minecraft:impossible" }
        }
    }));
    assert_eq!(
        advancement.parent,
        Some(ResourceLocation::parse("demo:story/parent").unwrap())
    );
    let id = advancement.id.clone();
    let mut manager = AdvancementManager::new(
        [(advancement.id.clone(), advancement)]
            .into_iter()
            .collect(),
    );
    let grant = manager
        .trigger_event("carol", &id, "minecraft:impossible")
        .unwrap();
    assert!(grant.advancement_completed);
    assert_eq!(manager.done_criteria("carol", &id).len(), 2);
    assert!(!manager.completed("nobody", &id));
}

#[test]
fn unknown_advancements_criteria_and_bad_requirements_are_rejected() {
    let id = ResourceLocation::parse("demo:story/root").unwrap();
    let mut manager = AdvancementManager::default();
    assert!(manager.trigger("alice", &id, "a").is_err());

    let advancement = advancement(json!({
        "criteria": { "a": { "trigger": "minecraft:test" } }
    }));
    let mut manager = AdvancementManager::new(
        [(advancement.id.clone(), advancement)]
            .into_iter()
            .collect(),
    );
    assert!(manager.trigger("alice", &id, "missing").is_err());

    assert!(Advancement::parse(
        ResourceLocation::parse("demo:bad").unwrap(),
        &json!({
            "criteria": { "a": { "trigger": "minecraft:test" } },
            "requirements": [["missing"]]
        })
    )
    .is_err());
}
