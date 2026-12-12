mod common;

use common::*;
use horizon_economy::Ledger;
use horizon_progression::{JobError, JobKind, JobService};

#[test]
fn awards_add_xp_money_and_levels() {
    let ledger = Ledger::in_memory();
    let mut service = JobService::new();
    let award = service
        .award(&ledger, "alice", JobKind::Mining, 3, "mine-1", &jobs())
        .unwrap();
    assert_eq!(award.xp_gained, 30);
    assert_eq!(award.money_paid, 30);
    assert_eq!(award.old_level, 1);
    assert_eq!(award.new_level, 3);
    assert_eq!(award.prestige, 0);
    assert!(!award.duplicate);
    assert_eq!(ledger.balance("alice"), 30);

    let profile = service.profile("alice", JobKind::Mining).unwrap();
    assert_eq!(profile.level, 3);
    assert_eq!(profile.xp, 10);
    assert_eq!(profile.total_xp, 30);
    assert_eq!(profile.total_money, 30);
}

#[test]
fn identical_retry_is_idempotent_and_reuse_is_rejected() {
    let ledger = Ledger::in_memory();
    let mut service = JobService::new();
    let first = service
        .award(&ledger, "alice", JobKind::Mining, 3, "mine-1", &jobs())
        .unwrap();
    let retry = service
        .award(&ledger, "alice", JobKind::Mining, 3, "mine-1", &jobs())
        .unwrap();
    assert!(retry.duplicate);
    assert_eq!(retry.xp_gained, first.xp_gained);
    assert_eq!(retry.money_paid, first.money_paid);
    assert_eq!(ledger.balance("alice"), 30, "money paid once");
    assert_eq!(
        service.profile("alice", JobKind::Mining).unwrap().total_xp,
        30,
        "xp granted once"
    );

    let reused = service.award(&ledger, "alice", JobKind::Mining, 4, "mine-1", &jobs());
    assert!(matches!(reused, Err(JobError::EventReuse(_))));
    assert_eq!(ledger.balance("alice"), 30);
}

#[test]
fn jobs_are_independent_and_rates_differ() {
    let ledger = Ledger::in_memory();
    let mut service = JobService::new();
    service
        .award(&ledger, "alice", JobKind::Fishing, 2, "fish-1", &jobs())
        .unwrap();
    service
        .award(&ledger, "alice", JobKind::Building, 2, "build-1", &jobs())
        .unwrap();
    let fishing = service.profile("alice", JobKind::Fishing).unwrap();
    let building = service.profile("alice", JobKind::Building).unwrap();
    assert_eq!(fishing.total_xp, 20);
    assert_eq!(building.total_xp, 4);
    assert_eq!(ledger.balance("alice"), 12);
    assert!(service.profile("alice", JobKind::Mining).is_none());
}

#[test]
fn prestige_resets_level_and_applies_multipliers() {
    let ledger = Ledger::in_memory();
    let mut service = JobService::new();
    let mut cfg = jobs();
    cfg.prestige_xp_required = 30;
    cfg.max_prestige = 2;

    let first = service
        .award(&ledger, "alice", JobKind::Mining, 4, "p-1", &cfg)
        .unwrap();
    assert_eq!(first.new_level, 1);
    assert_eq!(first.prestige, 1);
    assert_eq!(first.prestige_gained, 1);
    assert_eq!(ledger.balance("alice"), 40);

    let second = service
        .award(&ledger, "alice", JobKind::Mining, 1, "p-2", &cfg)
        .unwrap();
    // Prestige 1 gives +10% XP and money: 10 -> 11.
    assert_eq!(second.xp_gained, 11);
    assert_eq!(second.money_paid, 11);
    assert_eq!(ledger.balance("alice"), 51);
    let profile = service.profile("alice", JobKind::Mining).unwrap();
    assert_eq!(profile.total_xp, 51);
    assert_eq!(profile.level, 2);
    assert_eq!(profile.xp, 1);
}

#[test]
fn disabled_zero_actions_and_invalid_event_ids_are_rejected() {
    let ledger = Ledger::in_memory();
    let mut service = JobService::new();
    let mut disabled = jobs();
    disabled.enabled = false;
    assert!(matches!(
        service.award(&ledger, "alice", JobKind::Mining, 1, "e", &disabled),
        Err(JobError::Disabled)
    ));
    assert!(matches!(
        service.award(&ledger, "alice", JobKind::Mining, 0, "e", &jobs()),
        Err(JobError::NoActions)
    ));
    assert!(matches!(
        service.award(&ledger, "alice", JobKind::Mining, 1, "", &jobs()),
        Err(JobError::EmptyEventId)
    ));
    assert!(matches!(
        service.award(&ledger, "alice", JobKind::Mining, 1, "bad event", &jobs()),
        Err(JobError::InvalidEventId(_))
    ));
    assert_eq!(ledger.balance("alice"), 0);
}

#[test]
fn event_history_is_bounded() {
    let ledger = Ledger::in_memory();
    let mut service = JobService::new();
    let mut cfg = jobs();
    cfg.event_history = 2;
    for index in 0..3 {
        service
            .award(
                &ledger,
                "alice",
                JobKind::Mining,
                1,
                &format!("e-{index}"),
                &cfg,
            )
            .unwrap();
    }
    let profile = service.profile("alice", JobKind::Mining).unwrap();
    assert_eq!(profile.applied.len(), 2);
    assert!(!profile.applied.contains_key("e-0"));
    assert!(profile.applied.contains_key("e-2"));
}
