//! Golden payload bytes for protocol 763 against committed hex fixtures.
//!
//! A fixture change is a reviewed protocol change: the fixtures were produced
//! from the documented 1.20.1 packet layout, not from this crate's output.

mod common;

use common::*;
use horizon_blockentity::ItemStack;
use horizon_customitems::ResourcePackOffer;
use horizon_nbt::NbtTag;
use horizon_text::Component;
use horizon_ui::{
    clientbound, serverbound, ActionBar, BossBar, BossBarColor, BossBarDivision, ChatLine,
    ClickWindow, GameMode, MenuSlot, MenuType, MenuWindow, PackPrompt, PackRepublish, ScoreEntry,
    Scoreboard, ScoreboardPosition, SlotStack, TabEntry, TabList, TabListUiError, Title,
};

#[test]
fn protocol_ids_are_the_documented_1_20_1_values() {
    assert_eq!(serverbound::CLICK_CONTAINER, 0x0B);
    assert_eq!(clientbound::BOSS_BAR, 0x0B);
    assert_eq!(clientbound::CLEAR_TITLES, 0x0E);
    assert_eq!(clientbound::CLOSE_CONTAINER, 0x11);
    assert_eq!(clientbound::SET_CONTAINER_CONTENT, 0x12);
    assert_eq!(clientbound::SET_CONTAINER_PROPERTY, 0x13);
    assert_eq!(clientbound::SET_CONTAINER_SLOT, 0x14);
    // 0x2F is Open Book in 763; Open Screen moved to 0x30.
    assert_eq!(clientbound::OPEN_SCREEN, 0x30);
    assert_eq!(clientbound::RESOURCE_PACK, 0x40);
    assert_eq!(clientbound::SET_ACTION_BAR_TEXT, 0x46);
    assert_eq!(clientbound::DISPLAY_OBJECTIVE, 0x51);
    assert_eq!(clientbound::UPDATE_OBJECTIVES, 0x58);
    assert_eq!(clientbound::UPDATE_SCORE, 0x5B);
    assert_eq!(clientbound::SET_SUBTITLE_TEXT, 0x5D);
    assert_eq!(clientbound::SET_TITLE_TEXT, 0x5F);
    assert_eq!(clientbound::SET_TITLE_ANIMATION_TIMES, 0x60);
    assert_eq!(clientbound::SYSTEM_CHAT_MESSAGE, 0x64);
    assert_eq!(clientbound::SET_TAB_LIST_HEADER_AND_FOOTER, 0x65);
    assert_eq!(clientbound::PLAYER_INFO_REMOVE, 0x39);
    assert_eq!(clientbound::PLAYER_INFO_UPDATE, 0x3A);
}

#[test]
fn chat_and_action_bar_payloads_match_fixtures() {
    let line = ChatLine::from_component(&Component::plain("Server restart in 5m"));
    assert_eq!(
        encode_hex(&line.encode_payload()),
        encode_hex(&fixture("chat_line"))
    );
    assert!(line.to_plain().contains("Server restart in 5m"));

    let bar = ActionBar::text("Wave 3/5");
    assert_eq!(
        encode_hex(&bar.encode_payload()),
        encode_hex(&fixture("action_bar"))
    );
    assert_eq!(bar.to_plain(), "Wave 3/5");
}

#[test]
fn tab_list_payload_matches_fixture() {
    let list = TabList::new(ChatLine::text("Horizon"), ChatLine::text("online: 3"))
        .with_entries(vec![TabEntry::new("Alice", 42, GameMode::Survival)]);
    assert_eq!(
        encode_hex(&list.encode_payload()),
        encode_hex(&fixture("tab_list"))
    );
    assert!(list.to_plain().contains("Alice (42 ms, survival)"));
}

#[test]
fn scoreboard_payloads_match_fixtures() {
    let board = Scoreboard::new(
        "kills",
        ChatLine::text("Kills"),
        ScoreboardPosition::Sidebar,
    )
    .with_entries(vec![
        ScoreEntry {
            name: "Alice".to_string(),
            value: 7,
        },
        ScoreEntry {
            name: "Bob".to_string(),
            value: 3,
        },
    ]);
    assert_eq!(
        encode_hex(&board.encode_payload()),
        encode_hex(&fixture("scoreboard_display"))
    );
    assert_eq!(
        encode_hex(&board.encode_objective()),
        encode_hex(&fixture("scoreboard_objective"))
    );
    assert_eq!(
        encode_hex(&board.encode_score(0).expect("entry 0")),
        encode_hex(&fixture("scoreboard_score"))
    );
    assert!(board.encode_score(2).is_none());
    assert!(board.to_plain().contains("Alice: 7"));
}

#[test]
fn title_payloads_match_fixtures() {
    let title = Title::new(ChatLine::text("Round 1"))
        .with_subtitle(ChatLine::text("Fight!"))
        .with_times(10, 70, 20);
    assert_eq!(
        encode_hex(&title.encode_payload()),
        encode_hex(&fixture("title"))
    );
    assert_eq!(
        encode_hex(&title.encode_subtitle().expect("subtitle")),
        encode_hex(&fixture("title_subtitle"))
    );
    assert_eq!(
        encode_hex(&title.encode_times()),
        encode_hex(&fixture("title_times"))
    );
    assert_eq!(
        encode_hex(&title.encode_clear(false)),
        encode_hex(&fixture("title_clear"))
    );
    assert!(title.to_plain().contains("subtitle: Fight!"));
    assert!(Title::new(ChatLine::text("x")).encode_subtitle().is_none());
}

#[test]
fn boss_bar_payloads_match_fixtures() {
    let mut id = [0u8; 16];
    for (index, byte) in id.iter_mut().enumerate() {
        *byte = index as u8;
    }
    let mut bar = BossBar::new(id, ChatLine::text("Dragon"), 0.75);
    bar.color = BossBarColor::Red;
    bar.division = BossBarDivision::Ten;
    bar.darken_sky = true;
    assert_eq!(
        encode_hex(&bar.encode_payload()),
        encode_hex(&fixture("boss_bar"))
    );
    assert_eq!(
        encode_hex(&bar.encode_remove()),
        encode_hex(&fixture("boss_bar_remove"))
    );
    assert!(bar.to_plain().contains("colour red"));
    assert!(bar.to_plain().contains("division 10"));
}

#[test]
fn pack_prompt_payloads_match_fixtures() {
    let offer = ResourcePackOffer {
        url: "http://127.0.0.1:8080/pack.zip".to_string(),
        hash: pack_hash(),
        prompt: "Horizon resource pack".to_string(),
        forced: false,
    };
    let prompt =
        PackPrompt::from_offer(&offer, &pack_bytes(), &pack_settings(true)).expect("valid offer");
    assert_eq!(
        encode_hex(&prompt.encode_payload()),
        encode_hex(&fixture("pack_prompt"))
    );
    assert!(prompt.to_plain().contains(&pack_hash()));

    let mut minimal = offer.clone();
    minimal.prompt.clear();
    minimal.forced = true;
    let prompt = PackPrompt::from_offer(&minimal, &pack_bytes(), &pack_settings(false))
        .expect("valid offer");
    assert_eq!(
        encode_hex(&prompt.encode_payload()),
        encode_hex(&fixture("pack_prompt_minimal"))
    );
    assert!(prompt.forced);
    assert!(!prompt.auto_download);

    let republish = PackRepublish::new(&"a".repeat(40), &pack_hash());
    assert_eq!(
        encode_hex(&republish.encode_payload()),
        encode_hex(&fixture("pack_republish"))
    );
    assert!(republish.to_plain().contains(&"a".repeat(40)));
    assert!(republish.to_plain().contains(&pack_hash()));
}

fn chest_window() -> MenuWindow {
    let sword = ItemStack::new(1, "minecraft:diamond_sword", 1).with_damage(5);
    MenuWindow::new(
        1,
        4,
        ChatLine::text("Chest"),
        vec![
            MenuSlot::from_stack(0, &ItemStack::new(0, "minecraft:stone", 64), 1),
            MenuSlot::from_stack(1, &sword, 700),
            MenuSlot::empty(2),
        ],
    )
}

#[test]
fn menu_payloads_match_fixtures() {
    let window = chest_window();
    assert_eq!(
        encode_hex(&window.encode_payload()),
        encode_hex(&fixture("open_screen"))
    );
    assert_eq!(
        encode_hex(&window.encode_container_content()),
        encode_hex(&fixture("container_content"))
    );
    assert_eq!(
        encode_hex(&window.encode_slot(0).expect("slot 0")),
        encode_hex(&fixture("container_slot"))
    );
    assert_eq!(
        encode_hex(&window.encode_property(0, 200)),
        encode_hex(&fixture("container_property"))
    );
    assert_eq!(
        encode_hex(&window.encode_close()),
        encode_hex(&fixture("close_container"))
    );
    assert!(window.encode_slot(3).is_none());
    let plain = window.to_plain();
    assert!(plain.contains("minecraft:stone x64"));
    assert!(plain.contains("damage=5"));
    assert_eq!(
        window.slots[0].nbt_hash,
        horizon_ui::identity_hash("minecraft:stone", None)
    );
    assert_ne!(window.slots[0].nbt_hash, window.slots[1].nbt_hash);

    let hopper = MenuWindow::new(7, 0, ChatLine::text("Hopper"), Vec::new());
    assert_eq!(
        encode_hex(&hopper.encode_open_screen(MenuType::Hopper)),
        encode_hex(&fixture("open_screen_hopper"))
    );
}

#[test]
fn oversized_components_never_produce_invalid_json_on_the_wire() {
    let huge = "x".repeat(horizon_ui::MAX_CHAT_BYTES + 10);
    let mut writer = horizon_ui::PayloadWriter::new();
    writer.chat(&huge);
    let payload = writer.into_vec();
    // VarInt length + {"text":""} and nothing more: a valid empty component.
    let fallback = b"{\"text\":\"\"}";
    assert_eq!(payload.len(), 1 + fallback.len());
    assert_eq!(&payload[1..], fallback);
}

#[test]
fn click_window_payload_matches_fixture_and_round_trips() {
    let click = ClickWindow::new(
        1,
        4,
        7,
        0,
        0,
        Some(SlotStack {
            name: "minecraft:stone".to_string(),
            item_id: 1,
            count: 32,
            nbt: None,
        }),
    );
    let payload = click.encode_payload();
    assert_eq!(encode_hex(&payload), encode_hex(&fixture("click_window")));

    let decoded = ClickWindow::decode_payload(&payload, &Names).expect("decode");
    assert_eq!(decoded, click);

    let mut with_nbt = click.clone();
    with_nbt.carried = Some(SlotStack {
        name: "minecraft:diamond_sword".to_string(),
        item_id: 700,
        count: 1,
        nbt: Some(NbtTag::empty_compound()),
    });
    let decoded = ClickWindow::decode_payload(&with_nbt.encode_payload(), &Names).expect("decode");
    assert_eq!(decoded, with_nbt);

    let unknown = ClickWindow::decode_payload(
        &ClickWindow::new(
            1,
            4,
            7,
            0,
            0,
            Some(SlotStack {
                name: String::new(),
                item_id: 999,
                count: 1,
                nbt: None,
            }),
        )
        .encode_payload(),
        &Names,
    );
    assert!(unknown.is_err());
}

#[test]
fn a_decoded_outside_click_cannot_invent_items() {
    // A hostile client can send any slot number it likes; decoding it and
    // resolving it must still be a refusal that moves nothing.
    let outside = ClickWindow::new(
        1,
        4,
        horizon_ui::OUTSIDE_SLOT,
        0,
        horizon_ui::mode::NORMAL,
        Some(SlotStack {
            name: "minecraft:stone".to_string(),
            item_id: 1,
            count: 32,
            nbt: None,
        }),
    );
    let decoded = ClickWindow::decode_payload(&outside.encode_payload(), &Names).expect("decode");
    assert_eq!(decoded.slot, horizon_ui::OUTSIDE_SLOT);

    let view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10))]);
    let session = horizon_ui::WindowSession {
        window_id: 1,
        state_id: 4,
    };
    assert_eq!(
        decoded.resolve(&view, &session),
        horizon_ui::ClickOutcome::Rejected(horizon_ui::RejectReason::OutsideWindow)
    );
    assert_eq!(view.total(), 10);
}

struct Names;

impl horizon_ui::ItemNames for Names {
    fn name_of(&self, item_id: i32) -> Option<&str> {
        match item_id {
            1 => Some("minecraft:stone"),
            700 => Some("minecraft:diamond_sword"),
            _ => None,
        }
    }
}

fn uuid_from(start: u8) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = start.wrapping_add(index as u8);
    }
    out
}

#[test]
fn tab_list_player_info_and_remove_payloads_match_fixtures() {
    let list =
        TabList::new(ChatLine::text("Horizon"), ChatLine::text("online: 2")).with_entries(vec![
            TabEntry::new("Alice", 42, GameMode::Survival)
                .with_uuid(uuid_from(0))
                .with_display_name(ChatLine::text("Alice")),
            TabEntry::new("Bob", 7, GameMode::Creative)
                .with_uuid(uuid_from(16))
                .with_listed(false),
        ]);
    let payload = list.encode_entries_payload().expect("payload");
    assert_eq!(
        encode_hex(&payload),
        encode_hex(&fixture("tab_list_player_info"))
    );
    // Actions: add player | game mode | listed | latency | display name.
    assert_eq!(payload[0], 0x3D);

    let plain = list.to_plain();
    assert!(plain.contains("Alice (42 ms, survival)"), "{plain}");
    assert!(plain.contains("Bob (7 ms, creative, unlisted)"), "{plain}");

    assert_eq!(
        TabList::encode_remove_payload(&[uuid_from(0), uuid_from(16)]),
        fixture("tab_list_remove")
    );
}

#[test]
fn player_info_without_display_names_drops_that_action() {
    let list =
        TabList::new(ChatLine::text("Horizon"), ChatLine::text("online: 1")).with_entries(vec![
            TabEntry::new("Carol", 5, GameMode::Adventure).with_uuid(uuid_from(32)),
        ]);
    let payload = list.encode_entries_payload().expect("payload");
    assert_eq!(
        encode_hex(&payload),
        encode_hex(&fixture("tab_list_player_info_no_display"))
    );
    assert_eq!(payload[0], 0x1D);

    let renamed =
        TabList::new(ChatLine::text("h"), ChatLine::text("f")).with_entries(vec![TabEntry::new(
            "alice",
            0,
            GameMode::Survival,
        )
        .with_uuid(uuid_from(0))
        .with_display_name(ChatLine::text("Alice"))]);
    assert!(renamed.to_plain().contains(", profile alice)"));
}

#[test]
fn tab_entries_without_a_uuid_are_refused_not_hidden() {
    let list = TabList::new(ChatLine::text("h"), ChatLine::text("f"))
        .with_entries(vec![TabEntry::new("Alice", 1, GameMode::Survival)]);
    assert_eq!(
        list.encode_entries_payload(),
        Err(TabListUiError::MissingUuid("Alice".to_string()))
    );

    let empty = TabList::new(ChatLine::text("h"), ChatLine::text("f"));
    assert_eq!(
        empty.encode_entries_payload().expect("empty"),
        vec![0x1D, 0x00]
    );
    assert_eq!(TabList::encode_remove_payload(&[]), vec![0x00]);
}
