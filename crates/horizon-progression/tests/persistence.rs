mod common;

use common::*;
use horizon_economy::Ledger;
use horizon_progression::{
    HomeService, JobKind, JobProfile, JobService, ProgressionData, ProgressionStore, StoreError,
    WarpService, DATA_VERSION,
};
use std::collections::BTreeMap;

#[test]
fn data_round_trips_through_the_atomic_json_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("progression.json");

    let mut homes = HomeService::new();
    homes.set_home("alice", "base", loc(0), 5).unwrap();
    let mut warps = WarpService::new();
    warps
        .set_warp("spawn", loc(100), None, Some("Spawn".into()))
        .unwrap();
    let ledger = Ledger::in_memory();
    let mut job_service = JobService::new();
    job_service
        .award(&ledger, "alice", JobKind::Mining, 3, "m-1", &jobs())
        .unwrap();

    let data = ProgressionData::from_services(&homes, &warps, &job_service);
    let mut store = ProgressionStore::open(&path).unwrap();
    assert_eq!(store.data().version, DATA_VERSION);
    store.replace(data.clone());
    store.save().unwrap();
    assert!(path.exists());

    let reopened = ProgressionStore::open(&path).unwrap();
    assert_eq!(reopened.data(), &data);
    assert_eq!(reopened.data().homes["alice"]["base"], loc(0));
    assert_eq!(reopened.data().jobs["alice"][&JobKind::Mining].total_xp, 30);
}

#[test]
fn corrupt_or_future_versions_fail_loudly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("progression.json");
    std::fs::write(&path, b"{ not json").unwrap();
    assert!(matches!(
        ProgressionStore::open(&path),
        Err(StoreError::Json(_))
    ));

    let future = ProgressionData {
        version: DATA_VERSION + 1,
        homes: BTreeMap::new(),
        warps: BTreeMap::new(),
        jobs: BTreeMap::new(),
    };
    std::fs::write(&path, serde_json::to_vec(&future).unwrap()).unwrap();
    assert!(matches!(
        ProgressionStore::open(&path),
        Err(StoreError::UnsupportedVersion(version)) if version == DATA_VERSION + 1
    ));
}

#[test]
fn oversized_progression_file_surfaces_invalid_data_instead_of_empty_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oversized-progression.json");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(horizon_persistence::MAX_REGION_FILE_BYTES + 1)
        .unwrap();
    drop(file);

    let error = ProgressionStore::open(&path)
        .expect_err("oversized progression data must not silently default");
    let StoreError::Io(io_error) = error else {
        panic!("expected typed progression I/O error, got {error}");
    };
    assert_eq!(io_error.kind(), std::io::ErrorKind::InvalidData);
    let message = io_error.to_string();
    assert!(
        message.contains(&path.display().to_string())
            && message.contains(&(horizon_persistence::MAX_REGION_FILE_BYTES + 1).to_string())
            && message.contains(&horizon_persistence::MAX_REGION_FILE_BYTES.to_string()),
        "I/O error names path, size and limit: {message}"
    );
}

#[test]
fn reloaded_services_keep_homes_warps_and_job_progress() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("progression.json");
    let mut homes = HomeService::new();
    homes.set_home("alice", "base", loc(10), 5).unwrap();
    let mut warps = WarpService::new();
    warps
        .set_warp("mine", loc(20), Some("horizon.warp.mine".into()), None)
        .unwrap();
    let mut job_service = JobService::new();
    job_service
        .award(
            &Ledger::in_memory(),
            "alice",
            JobKind::Fishing,
            2,
            "f-1",
            &jobs(),
        )
        .unwrap();

    let mut store = ProgressionStore::open(&path).unwrap();
    store.replace(ProgressionData::from_services(&homes, &warps, &job_service));
    store.save().unwrap();

    let loaded = ProgressionStore::open(&path).unwrap();
    let homes2 = HomeService::from_homes(loaded.data().homes.clone());
    let warps2 = WarpService::from_warps(loaded.data().warps.clone());
    let jobs2 = JobService::from_profiles(loaded.data().jobs.clone());
    assert_eq!(homes2.get_home("alice", "base"), Some(&loc(10)));
    assert_eq!(warps2.get_warp("mine").unwrap().location, loc(20));
    assert_eq!(
        jobs2.profile("alice", JobKind::Fishing).unwrap().total_xp,
        20
    );
    assert_eq!(
        jobs2
            .profile("alice", JobKind::Fishing)
            .unwrap()
            .applied
            .len(),
        1
    );
}

#[test]
fn profiles_serialize_with_defaults_compatible_with_future_fields() {
    let profile = JobProfile::default();
    let json = serde_json::to_string(&profile).unwrap();
    assert!(json.contains("\"level\":1"));
    let decoded: JobProfile = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, profile);
}

#[test]
fn job_payout_is_idempotent_after_ledger_and_profile_restart() {
    let dir = tempfile::tempdir().unwrap();
    let ledger_path = dir.path().join("economy.journal");
    let data_path = dir.path().join("progression.json");
    let mut cfg = jobs();
    cfg.max_prestige = 0;

    let data = {
        let ledger = Ledger::open(&ledger_path, true).unwrap();
        let mut jobs = JobService::new();
        jobs.award(&ledger, "alice", JobKind::Mining, 3, "restart-1", &cfg)
            .unwrap();
        assert_eq!(ledger.balance("alice"), 30);
        ProgressionData::from_services(&HomeService::new(), &WarpService::new(), &jobs)
    };
    let mut store = ProgressionStore::open(&data_path).unwrap();
    store.replace(data);
    store.save().unwrap();

    let ledger = Ledger::open(&ledger_path, true).unwrap();
    let loaded = ProgressionStore::open(&data_path).unwrap();
    let mut jobs = JobService::from_profiles(loaded.data().jobs.clone());
    let retry = jobs
        .award(&ledger, "alice", JobKind::Mining, 3, "restart-1", &cfg)
        .unwrap();
    assert!(retry.duplicate);
    assert_eq!(
        ledger.balance("alice"),
        30,
        "no second payout after restart"
    );
    assert_eq!(
        jobs.profile("alice", JobKind::Mining).unwrap().total_xp,
        30,
        "no second XP grant after restart"
    );
}
