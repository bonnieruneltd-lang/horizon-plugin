mod common;

use common::*;
use horizon_core::RegionId;
use horizon_economy::Ledger;
use horizon_progression::{
    HomeService, JobKind, JobService, TeleportReason, TeleportRequest, TeleportService,
};
use std::sync::{Arc, Mutex};

#[test]
fn two_players_in_different_regions_keep_independent_cooldowns_and_homes() {
    use horizon_region::{Scheduler, TaskPriority};

    let mut initial = world();
    initial.set_player("alice", loc(0));
    initial.set_player("bob", loc(512));
    let mut homes = HomeService::new();
    homes.set_home("alice", "base", loc(10), 5).unwrap();
    homes.set_home("bob", "base", loc(522), 5).unwrap();
    let homes = Arc::new(homes);
    let world = Arc::new(Mutex::new(initial));
    let service = Arc::new(Mutex::new(TeleportService::new()));
    let cfg = {
        let mut cfg = common::homes();
        cfg.warmup_ticks = 0;
        cfg.cooldown_ticks = 0;
        Arc::new(cfg)
    };
    let scheduler = Scheduler::new([RegionId(0), RegionId(1)], 64);

    for (region, player, x) in [(RegionId(0), "alice", 10), (RegionId(1), "bob", 522)] {
        let world = Arc::clone(&world);
        let service = Arc::clone(&service);
        let homes = Arc::clone(&homes);
        let cfg = Arc::clone(&cfg);
        scheduler
            .post(region, 0, TaskPriority::Normal, move |_| {
                let mut world = world.lock().unwrap();
                let mut service = service.lock().unwrap();
                let request: TeleportRequest = homes
                    .request_home(&*world, &mut service, player, "base", cfg.as_ref())
                    .unwrap();
                service.complete(&mut *world, &request, region).unwrap();
                assert_eq!(world.location(player), Some(&loc(x)));
            })
            .unwrap();
    }

    scheduler.run_tick(RegionId(0));
    scheduler.run_tick(RegionId(1));
    let world = world.lock().unwrap();
    assert_eq!(world.location("alice"), Some(&loc(10)));
    assert_eq!(world.location("bob"), Some(&loc(522)));
    drop(world);
    let service = service.lock().unwrap();
    assert!(service.cooldown_until("alice").is_some());
    assert!(service.cooldown_until("bob").is_some());
}

#[test]
fn cross_region_home_teleports_in_both_directions_complete_without_deadlock() {
    use horizon_region::{Scheduler, TaskPriority};

    let mut initial = world();
    initial.set_player("alice", loc(0));
    initial.set_player("bob", loc(512));
    let mut homes = HomeService::new();
    homes.set_home("alice", "base", loc(512), 5).unwrap();
    homes.set_home("bob", "base", loc(0), 5).unwrap();
    let homes = Arc::new(homes);
    let world = Arc::new(Mutex::new(initial));
    let service = Arc::new(Mutex::new(TeleportService::new()));
    let cfg = {
        let mut cfg = common::homes();
        cfg.warmup_ticks = 0;
        cfg.cooldown_ticks = 0;
        Arc::new(cfg)
    };
    let scheduler = Scheduler::new([RegionId(0), RegionId(1)], 64);

    for (source, target, player) in [
        (RegionId(0), RegionId(1), "alice"),
        (RegionId(1), RegionId(0), "bob"),
    ] {
        let world = Arc::clone(&world);
        let service = Arc::clone(&service);
        let homes = Arc::clone(&homes);
        let cfg = Arc::clone(&cfg);
        scheduler
            .post(source, 0, TaskPriority::Normal, move |ctx| {
                let request = {
                    let mut service_guard = service.lock().unwrap();
                    let world_guard = world.lock().unwrap();
                    homes
                        .request_home(
                            &*world_guard,
                            &mut service_guard,
                            player,
                            "base",
                            cfg.as_ref(),
                        )
                        .unwrap()
                };
                let target_world = Arc::clone(&world);
                let target_service = Arc::clone(&service);
                ctx.post(target, 0, TaskPriority::Normal, move |_| {
                    let mut world = target_world.lock().unwrap();
                    let mut service = target_service.lock().unwrap();
                    service.complete(&mut *world, &request, target).unwrap();
                })
                .unwrap();
            })
            .unwrap();
    }

    // Each direction posts into the other region, so run both regions twice.
    for _ in 0..2 {
        scheduler.run_tick(RegionId(0));
        scheduler.run_tick(RegionId(1));
    }
    let world = world.lock().unwrap();
    assert_eq!(world.location("alice"), Some(&loc(512)));
    assert_eq!(world.location("bob"), Some(&loc(0)));
}

#[test]
fn concurrent_job_payouts_only_touch_their_own_player() {
    let ledger = Arc::new(Ledger::in_memory());
    let mut handles = Vec::new();
    for index in 0..4 {
        let ledger = Arc::clone(&ledger);
        handles.push(std::thread::spawn(move || {
            let player = format!("player{index}");
            let mut service = JobService::new();
            let mut cfg = jobs();
            cfg.max_prestige = 0;
            for event in 0..100 {
                service
                    .award(
                        &ledger,
                        &player,
                        JobKind::Mining,
                        1,
                        &format!("e-{event}"),
                        &cfg,
                    )
                    .unwrap();
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    for index in 0..4 {
        assert_eq!(ledger.balance(&format!("player{index}")), 1000);
    }
    assert_eq!(ledger.total_supply(), 4000);
}

#[test]
fn tpa_acceptance_from_another_region_returns_a_target_region_request() {
    let mut world = world();
    world.set_player("alice", loc(0));
    world.set_player("bob", loc(512));
    let mut tpa = horizon_progression::TpaService::new();
    let request = tpa
        .request(
            &world,
            "alice",
            "bob",
            &grants(&["horizon.tpa"]),
            &common::tpa(),
        )
        .unwrap();
    let mut teleports = TeleportService::new();
    let teleport = tpa
        .accept(
            request.id,
            "bob",
            &mut world,
            &mut teleports,
            &common::tpa(),
        )
        .unwrap();
    assert_eq!(teleport.reason, TeleportReason::Tpa);
    assert_eq!(teleport.target_region, RegionId(1));
    assert_eq!(teleport.source_region, RegionId(0));
}
