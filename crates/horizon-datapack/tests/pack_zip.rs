mod common;

use common::*;
use horizon_datapack::{
    Datapack, DatapackRegistry, FunctionRuntime, RecordingSink, ResourceLocation,
};
use std::collections::BTreeMap;

fn run_main(pack: &Datapack) -> Vec<String> {
    let runtime = FunctionRuntime::new(&pack.functions, &pack.function_tags);
    let mut sink = RecordingSink::default();
    let args: BTreeMap<String, String> = [("msg".into(), "zip".into())].into_iter().collect();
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
fn deflated_zip_pack_loads_and_runs() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("fixture.zip");
    std::fs::write(&path, zip_of(&sample_files())).unwrap();
    let pack = Datapack::load_zip(&path).unwrap();
    assert_eq!(pack.name, "fixture");
    assert_eq!(pack.functions.len(), 4);
    assert_eq!(pack.loot_tables.len(), 1);
    assert_eq!(pack.advancements.len(), 1);
    assert_eq!(pack.density_functions.len(), 1);
    assert_eq!(
        run_main(&pack),
        vec![
            "say hello",
            "say child",
            "say tagged",
            "say child",
            "say zip"
        ]
    );
}

#[test]
fn zip_pack_format_mismatch_and_corruption_are_errors() {
    let root = tempfile::tempdir().unwrap();
    let mut files = sample_files();
    files[0].1 = br#"{"pack":{"pack_format":14,"description":"old"}}"#.to_vec();
    let path = root.path().join("old.zip");
    std::fs::write(&path, zip_of(&files)).unwrap();
    assert!(Datapack::load_zip(&path).is_err());

    let good = zip_of(&sample_files());
    let path = root.path().join("broken.zip");
    std::fs::write(&path, &good[..good.len() / 2]).unwrap();
    assert!(Datapack::load_zip(&path).is_err());
}

fn namespaced(namespace: &str) -> Vec<(String, Vec<u8>)> {
    sample_files()
        .into_iter()
        .map(|(path, bytes)| {
            let path = path.replace("data/demo/", &format!("data/{namespace}/"));
            let bytes = String::from_utf8_lossy(&bytes)
                .replace("demo:", &format!("{namespace}:"))
                .into_bytes();
            (path, bytes)
        })
        .collect()
}

#[test]
fn four_pack_shapes_load_together() {
    let root = tempfile::tempdir().unwrap();
    for name in ["minecarts", "timber", "tectonic", "anti_seed_crack"] {
        write_pack(root.path(), name, 15, &namespaced(name));
    }
    let registry = DatapackRegistry::load_root(root.path()).unwrap();
    assert_eq!(registry.packs.len(), 4);
    for name in ["minecarts", "timber", "tectonic", "anti_seed_crack"] {
        assert!(
            registry
                .function(&ResourceLocation::parse(&format!("{name}:main")).unwrap())
                .is_some(),
            "{name} function missing"
        );
        assert!(
            registry
                .loot_table(&ResourceLocation::parse(&format!("{name}:chests/simple")).unwrap())
                .is_some(),
            "{name} loot missing"
        );
    }
    assert_eq!(registry.worldgen.density_count(), 4);
    assert_eq!(registry.worldgen.noise_count(), 4);
}

#[test]
fn unknown_resources_are_ignored() {
    let root = tempfile::tempdir().unwrap();
    let mut files = sample_files();
    files.push((
        "data/demo/structures/unknown.json".into(),
        b"{\"not\":\"a function\"}".to_vec(),
    ));
    files.push(("assets/demo/lang/en_us.json".into(), b"{}".to_vec()));
    write_pack(root.path(), "fixture", 15, &files);
    let pack = Datapack::load_directory(&root.path().join("fixture")).unwrap();
    assert_eq!(pack.functions.len(), 4);
    assert!(pack.warnings.is_empty());
}
