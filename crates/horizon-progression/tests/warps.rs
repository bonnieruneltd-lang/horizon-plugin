mod common;

use common::*;
use horizon_progression::{TeleportService, WarpError, WarpService};

#[test]
fn warps_can_be_set_listed_and_removed() {
    let mut service = WarpService::new();
    assert!(!service
        .set_warp("spawn", loc(0), None, Some("Spawn".into()))
        .unwrap());
    assert!(!service
        .set_warp("mine", loc(100), Some("horizon.warp.mine".into()), None)
        .unwrap());
    assert!(service.set_warp("spawn", loc(1), None, None).unwrap());
    assert_eq!(service.get_warp("spawn").unwrap().location, loc(1));
    assert_eq!(service.list_warps(), vec!["mine", "spawn"]);
    assert!(service.remove_warp("spawn"));
    assert!(!service.remove_warp("spawn"));
    assert!(matches!(
        service.set_warp("", loc(0), None, None),
        Err(WarpError::EmptyName)
    ));
}

#[test]
fn warp_permissions_are_enforced() {
    let mut world = world();
    world.set_player("alice", loc(0));
    let mut service = WarpService::new();
    service.set_warp("spawn", loc(100), None, None).unwrap();
    service
        .set_warp("vip", loc(200), Some("horizon.warp.vip".into()), None)
        .unwrap();
    let mut teleports = TeleportService::new();

    assert!(matches!(
        service.request_warp(
            &world,
            &mut teleports,
            "alice",
            &grants(&[]),
            "spawn",
            &warps()
        ),
        Err(WarpError::NoPermission(_))
    ));
    let request = service
        .request_warp(
            &world,
            &mut teleports,
            "alice",
            &grants(&["horizon.warps"]),
            "spawn",
            &warps(),
        )
        .unwrap();
    assert_eq!(request.ready_tick, 5);
    teleports.cancel("alice");

    assert!(matches!(
        service.request_warp(
            &world,
            &mut teleports,
            "alice",
            &grants(&["horizon.warps"]),
            "vip",
            &warps()
        ),
        Err(WarpError::NoPermission(_))
    ));
    service
        .request_warp(
            &world,
            &mut teleports,
            "alice",
            &grants(&["horizon.warps", "horizon.warp.*"]),
            "vip",
            &warps(),
        )
        .unwrap();
    assert!(matches!(
        service.request_warp(
            &world,
            &mut teleports,
            "alice",
            &grants(&["*"]),
            "missing",
            &warps()
        ),
        Err(WarpError::UnknownWarp(_))
    ));
}
