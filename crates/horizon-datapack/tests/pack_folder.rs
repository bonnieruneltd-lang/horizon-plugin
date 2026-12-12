mod common;

use common::*;
use horizon_core::config::Datapacks;
use horizon_datapack::{
    AdvancementManager, Datapack, DatapackRegistry, FunctionRuntime, LootRng, RecordingSink,
    ResourceLocation, RollContext,
};
use std::collections::BTreeMap;

fn run_main(pack: &Datapack) -> Vec<String> {
    let runtime = FunctionRuntime::new(&pack.functions, &pack.function_tags);
    let mut sink = RecordingSink::default();
    let args: BTreeMap<String, String> = [("msg".into(), "macro".into())].into_iter().collect();
    runtime
        .run(
            &ResourceLocation::parse("demo:main").unwrap(),
            Some(&args),
            &mut sink,
        )
        .unwrap();
    sink.commands
}

#[test]
fn folder_pack_loads_every_resource_kind_and_runs() {
    let root = tempfile::tempdir().unwrap();
    write_pack(root.path(), "fixture", 15, &sample_files());
    let pack = Datapack::load_directory(&root.path().join("fixture")).unwrap();
    assert_eq!(pack.metadata.as_ref().unwrap().pack_format, 15);
    assert_eq!(pack.metadata.as_ref().unwrap().description, "Fixture");
    assert_eq!(pack.functions.len(), 4);
    assert_eq!(pack.function_tags.len(), 1);
    assert_eq!(pack.loot_tables.len(), 1);
    assert_eq!(pack.advancements.len(), 1);
    assert_eq!(pack.density_functions.len(), 1);
    assert_eq!(pack.noise_settings.len(), 1);
    assert_eq!(
        run_main(&pack),
        vec![
            "say hello",
            "say child",
            "say tagged",
            "say child",
            "say macro"
        ]
    );

    let table = pack
        .loot_tables
        .get(&ResourceLocation::parse("demo:chests/simple").unwrap())
        .unwrap();
    let drops = table.roll(&RollContext::default(), &mut LootRng::new(1));
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].name, "minecraft:emerald");
    assert_eq!(drops[0].count, 2);

    let id = ResourceLocation::parse("demo:story/root").unwrap();
    let mut manager = AdvancementManager::new(pack.advancements.clone());
    assert!(
        manager
            .trigger("alice", &id, "a")
            .unwrap()
            .advancement_completed
    );

    let registry = DatapackRegistry::load_root(root.path()).unwrap();
    assert_eq!(registry.packs.len(), 1);
    assert_eq!(registry.worldgen.density_count(), 1);
    assert_eq!(registry.worldgen.noise_count(), 1);
    assert_eq!(
        registry
            .worldgen
            .density(&ResourceLocation::parse("demo:noise").unwrap())
            .unwrap()
            .kind,
        "noise"
    );
}

#[test]
fn datapack_registry_respects_the_enabled_flag_and_directories() {
    let root = tempfile::tempdir().unwrap();
    write_pack(root.path(), "fixture", 15, &sample_files());
    let mut settings = Datapacks {
        enabled: true,
        directories: vec![root.path().to_string_lossy().to_string()],
        minecarts: true,
        timber: true,
        tectonic: true,
        anti_seed_crack: true,
    };
    let registry = DatapackRegistry::load(&settings).unwrap();
    assert_eq!(registry.packs.len(), 1);
    assert!(registry
        .function(&ResourceLocation::parse("demo:main").unwrap())
        .is_some());

    settings.enabled = false;
    let disabled = DatapackRegistry::load(&settings).unwrap();
    assert!(disabled.packs.is_empty());
    assert!(disabled.functions.is_empty());
}

#[test]
fn pack_format_mismatch_and_missing_manifest_are_errors() {
    let root = tempfile::tempdir().unwrap();
    write_pack(root.path(), "old", 14, &sample_files());
    assert!(Datapack::load_directory(&root.path().join("old")).is_err());

    let empty = root.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(Datapack::load_directory(&empty).is_err());
}

#[test]
fn later_packs_override_duplicate_resources() {
    let root = tempfile::tempdir().unwrap();
    let meta = |name: &str| {
        vec![(
            "pack.mcmeta".to_string(),
            format!(r#"{{"pack":{{"pack_format":15,"description":"{name}"}}}}"#).into_bytes(),
        )]
    };
    let first = {
        let mut files = meta("first");
        files.push((
            "data/demo/functions/entry.mcfunction".into(),
            b"say first\n".to_vec(),
        ));
        files
    };
    let second = {
        let mut files = meta("second");
        files.push((
            "data/demo/functions/entry.mcfunction".into(),
            b"say second\n".to_vec(),
        ));
        files
    };
    write_pack(root.path(), "a_pack", 15, &first);
    write_pack(root.path(), "b_pack", 15, &second);
    let registry = DatapackRegistry::load_root(root.path()).unwrap();
    let function = registry
        .function(&ResourceLocation::parse("demo:entry").unwrap())
        .unwrap();
    let runtime = FunctionRuntime::new(&registry.functions, &registry.function_tags);
    let mut sink = RecordingSink::default();
    runtime.run(&function.id, None, &mut sink).unwrap();
    assert_eq!(sink.commands, vec!["say second"]);
}
