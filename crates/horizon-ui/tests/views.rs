//! View-model snapshots: spawner and terminal panels equal library state and
//! expose no mutation path; every model has a plain-text fallback.

mod common;

use common::*;
use horizon_automation::{NetworkItem, Spawner, TerminalEntry};
use horizon_core::config::{GuiSpawnerSettings, RedstoneMode, SpawnerTierSettings};
use horizon_customitems::ResourcePackOffer;
use horizon_ui::{
    ActionBar, BossBar, BossBarColor, BossBarDivision, ChatLine, GameMode, MenuSlot, MenuWindow,
    PackPrompt, PackRepublish, ScoreEntry, Scoreboard, ScoreboardPosition, SpawnerMenu, TabList,
    TerminalMenu, Title,
};
use std::collections::BTreeMap;

fn spawner_settings(redstone_mode: RedstoneMode) -> GuiSpawnerSettings {
    let mut tiers = BTreeMap::new();
    tiers.insert(
        "iron".to_string(),
        SpawnerTierSettings {
            interval_ticks: 10,
            items_per_cycle: 2,
            xp_per_cycle: 1,
            max_buffer: 8,
            item: "minecraft:iron_ingot".to_string(),
            redstone_mode,
        },
    );
    GuiSpawnerSettings {
        enabled: true,
        default_tier: "iron".to_string(),
        buffer_capacity: 16,
        tiers,
    }
}

#[test]
fn spawner_menu_snapshot_equals_library_state() {
    let settings = spawner_settings(RedstoneMode::Ignore);
    let mut spawner = Spawner::new("iron");
    spawner.tick(25, false, &settings).expect("tick");
    let gui = spawner.gui(&settings).expect("gui");
    assert_eq!(gui.progress_percent, 50);

    let menu = SpawnerMenu::from_gui(&gui);
    assert_eq!(menu.tier, gui.tier);
    assert_eq!(menu.progress_percent, gui.progress_percent);
    assert_eq!(menu.buffer_items, gui.buffer_items);
    assert_eq!(menu.buffer_xp, gui.buffer_xp);
    assert_eq!(menu.active, gui.active);
    assert_eq!(menu.redstone_mode, gui.redstone_mode);
    assert_eq!(menu.output_item, gui.output_item);
    assert!(menu.active);

    let plain = menu.to_plain();
    assert!(plain.contains("iron"));
    assert!(plain.contains("50%"));
    assert!(plain.contains("minecraft:iron_ingot"));
    assert!(plain.contains("ignore"));
}

#[test]
fn spawner_menu_reports_redstone_behaviour_without_colour() {
    let settings = spawner_settings(RedstoneMode::Powered);
    let mut spawner = Spawner::new("iron");
    spawner.tick(5, false, &settings).expect("tick");
    let menu = SpawnerMenu::from_gui(&spawner.gui(&settings).expect("gui"));
    assert!(!menu.active);
    assert!(menu.to_plain().contains("idle"));
    assert!(menu.to_plain().contains("powered"));
}

#[test]
fn terminal_menu_snapshot_equals_library_state() {
    let entries = vec![
        TerminalEntry {
            item: NetworkItem::new("minecraft:stone", 128).with_nbt_hex("0a0000"),
            chests: 2,
        },
        TerminalEntry {
            item: NetworkItem::new("minecraft:diamond", 64),
            chests: 1,
        },
    ];
    let source = entries.clone();
    let menu = TerminalMenu::from_entries(&entries);

    assert_eq!(menu.len(), 2);
    assert_eq!(menu.total_items, 192);
    for (view, entry) in menu.entries.iter().zip(source.iter()) {
        assert_eq!(view.id, entry.item.id);
        assert_eq!(view.count, entry.item.count);
        assert_eq!(view.nbt_present, entry.item.nbt.is_some());
        assert_eq!(view.chests, entry.chests);
        assert_eq!(
            view.identity_hash,
            horizon_ui::identity_hash_hex(&entry.item.id, entry.item.nbt.as_deref())
        );
    }
    // Building the view is a copy: the network entries are untouched and no
    // withdraw path exists on the view (it only exposes read-only fields).
    assert_eq!(entries, source);

    let plain = menu.to_plain();
    assert!(plain.contains("minecraft:stone x128"));
    assert!(plain.contains("nbt yes"));
    assert!(plain.contains("2 chests"));
    assert!(plain.contains("192 items"));
}

#[test]
fn terminal_menu_new_accepts_a_vec_and_matches_from_entries() {
    let entries = vec![TerminalEntry {
        item: NetworkItem::new("minecraft:stone", 7),
        chests: 1,
    }];
    let from_vec = TerminalMenu::new(entries.clone());
    let from_slice = TerminalMenu::from_entries(&entries);
    assert_eq!(from_vec, from_slice);
    assert_eq!(TerminalMenu::from(entries.clone()).total_items, 7);
    assert_eq!(entries[0].item.count, 7);
}

#[test]
fn menu_window_can_be_built_from_items_with_a_registry_map() {
    let items = vec![
        Some(stack(0, "minecraft:stone", 64)),
        None,
        Some(stack(0, "minecraft:dirt", 3)),
    ];
    let window = MenuWindow::from_items(1, 2, ChatLine::text("Chest"), &items, |id| match id {
        "minecraft:stone" => 1,
        "minecraft:dirt" => 9,
        _ => 0,
    });
    assert_eq!(window.size(), 3);
    assert_eq!(window.slots[0].item_id, 1);
    assert_eq!(window.slots[1].count, 0);
    assert_eq!(window.slots[2].item_id, 9);
    assert_eq!(window.slots[2].count, 3);
}

#[test]
fn every_view_model_has_a_non_empty_plain_fallback() {
    let line = ChatLine::text("hello");
    let action_bar = ActionBar::text("wave");
    let tab = TabList::new(ChatLine::text("h"), ChatLine::text("f"));
    let board = Scoreboard::new(
        "kills",
        ChatLine::text("Kills"),
        ScoreboardPosition::Sidebar,
    )
    .with_entries(vec![ScoreEntry {
        name: "Alice".to_string(),
        value: 1,
    }]);
    let title = Title::new(ChatLine::text("Round 1")).with_times(1, 2, 3);
    let bar = BossBar::new([0u8; 16], ChatLine::text("Dragon"), 0.5);
    let menu = MenuWindow::new(
        1,
        2,
        ChatLine::text("Chest"),
        vec![MenuSlot::from_stack(0, &stack(0, "minecraft:stone", 1), 1)],
    );
    let offer = ResourcePackOffer {
        url: "http://127.0.0.1:8080/pack.zip".to_string(),
        hash: pack_hash(),
        prompt: "Horizon resource pack".to_string(),
        forced: false,
    };
    let prompt =
        PackPrompt::from_offer(&offer, &pack_bytes(), &pack_settings(true)).expect("offer");
    let republish = PackRepublish::new(&pack_hash(), &"b".repeat(40));
    let spawner = SpawnerMenu::from_gui(
        &Spawner::new("iron")
            .gui(&spawner_settings(RedstoneMode::Ignore))
            .expect("gui"),
    );
    let terminal = TerminalMenu::from_entries(&[TerminalEntry {
        item: NetworkItem::new("minecraft:stone", 1),
        chests: 1,
    }]);

    let plains = [
        line.to_plain(),
        action_bar.to_plain(),
        tab.to_plain(),
        board.to_plain(),
        title.to_plain(),
        bar.to_plain(),
        menu.to_plain(),
        prompt.to_plain(),
        republish.to_plain(),
        spawner.to_plain(),
        terminal.to_plain(),
    ];
    for plain in plains {
        assert!(!plain.trim().is_empty(), "plain fallback must not be empty");
    }
    assert_eq!(GameMode::Creative.as_str(), "creative");
}

#[test]
fn no_panel_reports_state_only_through_colour() {
    // Colour and division are rendered as names, not as a colour swatch.
    let mut bar = BossBar::new([7u8; 16], ChatLine::text("Dragon"), 0.25);
    bar.color = BossBarColor::Red;
    bar.division = BossBarDivision::Ten;
    let plain = bar.to_plain();
    assert!(plain.contains("red"), "{plain}");
    assert!(plain.contains("10"), "{plain}");
    assert!(plain.contains("25%"), "{plain}");

    // Scoreboard position and values are names and numbers.
    let board = Scoreboard::new(
        "kills",
        ChatLine::text("Kills"),
        ScoreboardPosition::BelowName,
    )
    .with_entries(vec![ScoreEntry {
        name: "Alice".to_string(),
        value: 7,
    }]);
    assert!(board.to_plain().contains("below_name"));
    assert!(board.to_plain().contains("Alice: 7"));

    // Spawner state (active/idle) and redstone behaviour are words.
    let settings = spawner_settings(RedstoneMode::Unpowered);
    let spawner = SpawnerMenu::from_gui(&Spawner::new("iron").gui(&settings).expect("gui"));
    let plain = spawner.to_plain();
    assert!(plain.contains("active"), "{plain}");
    assert!(plain.contains("0%"), "{plain}");
    assert!(plain.contains("unpowered"), "{plain}");

    // A damaged, renamed menu slot keeps damage, name and NBT hash in plain
    // text instead of relying on the item's colour or tooltip.
    let sword = stack(0, "minecraft:diamond_sword", 1)
        .with_damage(7)
        .with_custom_name(r#"{"text":"Ruby"}"#);
    let window = MenuWindow::new(
        1,
        2,
        ChatLine::text("Chest"),
        vec![MenuSlot::from_stack(0, &sword, 5)],
    );
    let plain = window.to_plain();
    assert!(plain.contains("damage=7"), "{plain}");
    assert!(plain.contains("Ruby"), "{plain}");
    assert!(plain.contains(&window.slots[0].nbt_hash), "{plain}");
}
