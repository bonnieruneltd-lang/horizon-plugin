mod common;

use common::*;
use horizon_core::config::LogoutPenalty;
use horizon_ops::{CombatError, CombatTagService};

#[test]
fn tagging_marks_both_players_until_the_duration_expires() {
    let mut tags = CombatTagService::new();
    let cfg = combat();
    let result = tags.tag("alice", "bob", 100, &cfg).unwrap();
    assert_eq!(result.attacker_until, 400);
    assert_eq!(result.victim_until, 400);
    assert!(tags.is_tagged("alice", 399));
    assert!(tags.is_tagged("bob", 399));
    assert!(!tags.is_tagged("alice", 400));
    assert_eq!(tags.remaining("bob", 250), 150);
    assert_eq!(tags.active(399), vec!["alice", "bob"]);
    tags.tick(400);
    assert!(tags.active(400).is_empty());
}

#[test]
fn reuse_extends_tags_instead_of_shortening_them() {
    let mut tags = CombatTagService::new();
    let cfg = combat();
    tags.tag("alice", "bob", 100, &cfg).unwrap();
    let result = tags.tag("bob", "alice", 300, &cfg).unwrap();
    assert_eq!(result.attacker_until, 600);
    assert_eq!(result.victim_until, 600);
}

#[test]
fn logout_penalties_follow_the_configured_mode() {
    let modes = [
        (LogoutPenalty::None, false, false),
        (LogoutPenalty::DropItems, true, false),
        (LogoutPenalty::Kill, false, true),
        (LogoutPenalty::DropAndKill, true, true),
    ];
    for (mode, drop_items, kill) in modes {
        let mut cfg = combat();
        cfg.logout_penalty = mode;
        let mut tags = CombatTagService::new();
        tags.tag("alice", "bob", 0, &cfg).unwrap();
        let result = tags.on_logout("bob", 100, &cfg);
        assert!(result.tagged);
        assert_eq!(result.drop_items, drop_items);
        assert_eq!(result.kill, kill);
        assert_eq!(result.xp_loss_percent, cfg.xp_loss_percent);
        assert!(!tags.is_tagged("bob", 100), "tag cleared on logout");
    }

    let mut cfg = combat();
    cfg.logout_penalty = LogoutPenalty::DropAndKill;
    let mut tags = CombatTagService::new();
    tags.tag("alice", "bob", 0, &cfg).unwrap();
    let untagged = tags.on_logout("carol", 100, &cfg);
    assert!(!untagged.tagged);
    assert!(!untagged.drop_items && !untagged.kill);
    assert_eq!(untagged.xp_loss_percent, 0);
}

#[test]
fn teleport_is_blocked_only_while_tagged_and_configured() {
    let mut tags = CombatTagService::new();
    let mut cfg = combat();
    cfg.prevent_teleport = true;
    tags.tag("alice", "bob", 0, &cfg).unwrap();
    assert!(!tags.can_teleport("bob", 10, &cfg));
    assert!(tags.can_teleport("bob", 400, &cfg));
    assert!(tags.can_teleport("carol", 10, &cfg));

    cfg.prevent_teleport = false;
    assert!(tags.can_teleport("bob", 10, &cfg));
}

#[test]
fn disabled_and_self_tags_are_rejected() {
    let mut tags = CombatTagService::new();
    let mut cfg = combat();
    cfg.enabled = false;
    assert!(matches!(
        tags.tag("alice", "bob", 0, &cfg),
        Err(CombatError::Disabled)
    ));
    cfg.enabled = true;
    assert!(matches!(
        tags.tag("alice", "alice", 0, &cfg),
        Err(CombatError::SamePlayer)
    ));
}
