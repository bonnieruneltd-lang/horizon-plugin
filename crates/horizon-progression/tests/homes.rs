mod common;

use common::*;
use horizon_progression::{HomeError, HomeService, TeleportReason, TeleportService};

#[test]
fn homes_are_limited_replaced_listed_and_removed() {
    let mut service = HomeService::new();
    assert!(!service.set_home("alice", "base", loc(0), 2).unwrap());
    assert!(!service.set_home("alice", "mine", loc(100), 2).unwrap());
    assert!(matches!(
        service.set_home("alice", "third", loc(200), 2),
        Err(HomeError::MaxHomes { max: 2 })
    ));
    assert!(service.set_home("alice", "base", loc(10), 2).unwrap());
    assert_eq!(service.get_home("alice", "base"), Some(&loc(10)));
    assert_eq!(service.list_homes("alice"), vec!["base", "mine"]);
    assert_eq!(service.home_count("alice"), 2);
    assert!(service.remove_home("alice", "mine"));
    assert!(!service.remove_home("alice", "mine"));
    assert!(matches!(
        service.set_home("alice", "", loc(0), 2),
        Err(HomeError::EmptyName)
    ));
    // Another player starts empty.
    assert_eq!(service.home_count("bob"), 0);
}

#[test]
fn request_home_checks_config_and_unknown_names() {
    let mut world = world();
    world.set_player("alice", loc(0));
    let mut service = HomeService::new();
    service.set_home("alice", "base", loc(100), 5).unwrap();
    let mut teleports = TeleportService::new();
    let mut disabled = homes();
    disabled.enabled = false;
    assert!(matches!(
        service.request_home(&world, &mut teleports, "alice", "base", &disabled),
        Err(HomeError::Disabled)
    ));
    assert!(matches!(
        service.request_home(&world, &mut teleports, "alice", "missing", &homes()),
        Err(HomeError::UnknownHome(_))
    ));

    let request = service
        .request_home(&world, &mut teleports, "alice", "base", &homes())
        .unwrap();
    assert_eq!(request.reason, TeleportReason::Home);
    assert_eq!(request.destination, loc(100));
    assert_eq!(request.ready_tick, 10);
}
