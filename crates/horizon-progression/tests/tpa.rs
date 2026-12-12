mod common;

use common::*;
use horizon_progression::{TeleportService, TpaError, TpaService};

#[test]
fn tpa_requests_validate_self_offline_permission_and_duplicates() {
    let mut world = world();
    world.set_player("alice", loc(0));
    world.set_player("bob", loc(100));
    let mut service = TpaService::new();
    let perms = grants(&["horizon.tpa"]);

    assert!(matches!(
        service.request(&world, "alice", "alice", &perms, &tpa()),
        Err(TpaError::SelfRequest)
    ));
    assert!(matches!(
        service.request(&world, "alice", "nobody", &perms, &tpa()),
        Err(TpaError::TargetOffline(_))
    ));
    assert!(matches!(
        service.request(&world, "alice", "bob", &grants(&[]), &tpa()),
        Err(TpaError::NoPermission)
    ));

    let request = service
        .request(&world, "alice", "bob", &perms, &tpa())
        .unwrap();
    assert_eq!(request.destination, loc(100));
    assert_eq!(request.expires_tick, 50);
    assert!(matches!(
        service.request(&world, "alice", "bob", &perms, &tpa()),
        Err(TpaError::AlreadyRequested)
    ));
    assert_eq!(service.pending_for("bob").len(), 1);
}

#[test]
fn accept_creates_a_warmup_teleport_to_the_current_target_position() {
    let mut world = world();
    world.set_player("alice", loc(0));
    world.set_player("bob", loc(100));
    let mut service = TpaService::new();
    let mut teleports = TeleportService::new();
    let perms = grants(&["horizon.tpa"]);
    let request = service
        .request(&world, "alice", "bob", &perms, &tpa())
        .unwrap();

    assert!(matches!(
        service.accept(request.id, "alice", &mut world, &mut teleports, &tpa()),
        Err(TpaError::NotYourRequest(_))
    ));

    // Bob moves after the request; acceptance uses his current location.
    let moved = loc(150);
    world.set_player("bob", moved.clone());
    let teleport = service
        .accept(request.id, "bob", &mut world, &mut teleports, &tpa())
        .unwrap();
    assert_eq!(teleport.destination, moved);
    assert_eq!(teleport.ready_tick, 5);
    assert_eq!(service.pending_count(), 0);
    assert_eq!(service.cooldown_until("alice"), Some(10));

    assert!(matches!(
        service.request(&world, "alice", "bob", &perms, &tpa()),
        Err(TpaError::Cooldown { until: 10 })
    ));
    world.set_tick(10);
    let next = service
        .request(&world, "alice", "bob", &perms, &tpa())
        .unwrap();
    assert!(next.id > request.id);
}

#[test]
fn deny_expiry_and_unknown_requests_are_handled() {
    let mut world = world();
    world.set_player("alice", loc(0));
    world.set_player("bob", loc(100));
    world.set_player("carol", loc(200));
    let mut service = TpaService::new();
    let perms = grants(&["horizon.tpa"]);

    let first = service
        .request(&world, "alice", "bob", &perms, &tpa())
        .unwrap();
    assert!(matches!(
        service.deny(first.id, "carol"),
        Err(TpaError::NotYourRequest(_))
    ));
    let denied = service.deny(first.id, "bob").unwrap();
    assert_eq!(denied.requester, "alice");
    assert!(matches!(
        service.deny(first.id, "bob"),
        Err(TpaError::UnknownRequest(_))
    ));

    let second = service
        .request(&world, "alice", "bob", &perms, &tpa())
        .unwrap();
    world.set_tick(50);
    let expired = service.expire(50);
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].id, second.id);
    assert_eq!(service.pending_count(), 0);

    let third = service
        .request(&world, "alice", "carol", &perms, &tpa())
        .unwrap();
    world.set_tick(100);
    assert!(matches!(
        service.accept(
            third.id,
            "carol",
            &mut world,
            &mut TeleportService::new(),
            &tpa()
        ),
        Err(TpaError::Expired(_))
    ));
    assert_eq!(service.pending_count(), 0);
}
