mod common;

use common::*;
use horizon_core::RegionId;
use horizon_progression::{
    TeleportError, TeleportReason, TeleportRequest, TeleportService, TestTeleportWorld,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn warmup_delays_completion_and_cooldown_starts_at_completion() {
    let mut world = world();
    world.set_player("alice", loc(0));
    let mut service = TeleportService::new();
    let request = service
        .request(&world, "alice", loc(100), 10, 20, TeleportReason::Home)
        .unwrap();
    assert_eq!(request.ready_tick, 10);
    assert!(!request.is_cross_region());
    assert!(service.is_pending("alice"));

    let error = service
        .complete(&mut world, &request, RegionId(0))
        .unwrap_err();
    assert!(matches!(
        error,
        TeleportError::NotReady {
            ready_tick: 10,
            now: 0
        }
    ));
    assert!(world.teleports().is_empty());

    world.set_tick(10);
    service.complete(&mut world, &request, RegionId(0)).unwrap();
    assert_eq!(world.location("alice"), Some(&loc(100)));
    assert_eq!(world.teleports().len(), 1);
    assert!(!service.is_pending("alice"));
    assert_eq!(service.cooldown_until("alice"), Some(30));

    let error = service
        .request(&world, "alice", loc(200), 0, 20, TeleportReason::Home)
        .unwrap_err();
    assert!(matches!(error, TeleportError::Cooldown { until: 30 }));
    world.set_tick(30);
    service
        .request(&world, "alice", loc(200), 0, 20, TeleportReason::Home)
        .unwrap();
    service.cancel("alice");
}

#[test]
fn moving_cancels_a_pending_teleport() {
    let mut world = world();
    world.set_player("alice", loc(0));
    let mut service = TeleportService::new();
    let request = service
        .request(&world, "alice", loc(100), 10, 0, TeleportReason::Home)
        .unwrap();
    world.set_player("alice", loc(25));
    world.set_tick(10);
    let error = service
        .complete(&mut world, &request, RegionId(0))
        .unwrap_err();
    assert!(matches!(error, TeleportError::Moved));
    assert!(!service.is_pending("alice"));
    assert_eq!(world.location("alice"), Some(&loc(25)));
    assert!(world.teleports().is_empty());
}

#[test]
fn rotating_in_place_does_not_cancel_the_teleport() {
    let mut world = world();
    world.set_player("alice", loc(0));
    let mut service = TeleportService::new();
    let request = service
        .request(&world, "alice", loc(100), 0, 0, TeleportReason::Home)
        .unwrap();
    world.set_player("alice", loc(0).with_rotation(90.0, 15.0));
    service.complete(&mut world, &request, RegionId(0)).unwrap();
    assert_eq!(world.location("alice"), Some(&loc(100)));
}

#[test]
fn cross_region_completion_requires_the_target_region() {
    let mut world = world();
    world.set_player("alice", loc(0));
    let mut service = TeleportService::new();
    let request = service
        .request(&world, "alice", loc(512), 0, 0, TeleportReason::Warp)
        .unwrap();
    assert!(request.is_cross_region());
    assert_eq!(request.target_region, RegionId(1));

    let error = service
        .complete(&mut world, &request, RegionId(0))
        .unwrap_err();
    assert!(matches!(
        error,
        TeleportError::WrongRegion {
            expected: RegionId(1),
            actual: RegionId(0)
        }
    ));
    service.complete(&mut world, &request, RegionId(1)).unwrap();
    assert_eq!(world.location("alice"), Some(&loc(512)));
}

#[test]
fn unloaded_targets_and_offline_players_are_refused() {
    let mut world = TestTeleportWorld::default();
    world.load_region(RegionId(0));
    world.set_player("alice", loc(0));
    let mut service = TeleportService::new();
    assert!(matches!(
        service.request(&world, "alice", loc(512), 0, 0, TeleportReason::Home),
        Err(TeleportError::UnloadedRegion(RegionId(1)))
    ));
    assert!(matches!(
        service.request(&world, "bob", loc(0), 0, 0, TeleportReason::Home),
        Err(TeleportError::UnknownPlayer(_))
    ));
}

#[test]
fn only_one_pending_request_per_player() {
    let mut world = world();
    world.set_player("alice", loc(0));
    let mut service = TeleportService::new();
    service
        .request(&world, "alice", loc(100), 0, 0, TeleportReason::Home)
        .unwrap();
    assert!(matches!(
        service.request(&world, "alice", loc(200), 0, 0, TeleportReason::Warp),
        Err(TeleportError::Pending)
    ));
    assert!(service.cancel("alice"));
    service
        .request(&world, "alice", loc(200), 0, 0, TeleportReason::Warp)
        .unwrap();
}

#[test]
fn teleport_started_during_a_region_tick_posts_and_completes_without_deadlock() {
    use horizon_region::{Scheduler, TaskPriority};

    let mut initial = world();
    initial.set_player("alice", loc(0));
    let world = Arc::new(Mutex::new(initial));
    let service = Arc::new(Mutex::new(TeleportService::new()));
    let scheduler = Scheduler::new([RegionId(0), RegionId(1)], 64);

    let source_world = Arc::clone(&world);
    let source_service = Arc::clone(&service);
    scheduler
        .post(RegionId(0), 0, TaskPriority::Normal, move |ctx| {
            let request: TeleportRequest = {
                let mut service = source_service.lock().unwrap();
                let world = source_world.lock().unwrap();
                service
                    .request(&*world, "alice", loc(512), 0, 0, TeleportReason::Home)
                    .unwrap()
            };
            let target_world = Arc::clone(&source_world);
            let target_service = Arc::clone(&source_service);
            ctx.post(RegionId(1), 0, TaskPriority::Normal, move |_| {
                let mut world = target_world.lock().unwrap();
                let mut service = target_service.lock().unwrap();
                service
                    .complete(&mut *world, &request, RegionId(1))
                    .unwrap();
            })
            .unwrap();
        })
        .unwrap();

    scheduler.run_tick(RegionId(0));
    assert_eq!(
        world.lock().unwrap().location("alice"),
        Some(&loc(0)),
        "source tick must not move the player"
    );
    scheduler.run_tick(RegionId(1));
    assert_eq!(world.lock().unwrap().location("alice"), Some(&loc(512)));

    // The whole flow completed; no lock is held across an await anywhere.
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_clone = Arc::clone(&done);
    scheduler
        .post(RegionId(0), 0, TaskPriority::Normal, move |_| {
            done_clone.store(true, std::sync::atomic::Ordering::SeqCst);
        })
        .unwrap();
    scheduler.run_tick(RegionId(0));
    assert!(done.load(std::sync::atomic::Ordering::SeqCst));
    std::thread::sleep(Duration::from_millis(1));
}
