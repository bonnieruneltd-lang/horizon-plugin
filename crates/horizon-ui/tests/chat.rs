//! Chat injection matrix: player text must stay text.

mod common;

use common::*;
use horizon_ops::{ChatFormatter, FormattedChat};
use horizon_text::{ClickEvent, Component, HoverEvent, Style};
use horizon_ui::{escape_markup, format_player_chat, ChatLine, ChatUiError};

fn format(name: &str, message: &str) -> ChatLine {
    format_player_chat(&ChatFormatter, &identity(name), message, &chat_settings()).expect("formats")
}

/// Visible text of a chat component tree, root text plus every child.
fn json_plain(value: &serde_json::Value) -> String {
    let mut out = value
        .get("text")
        .and_then(|text| text.as_str())
        .unwrap_or_default()
        .to_string();
    if let Some(children) = value.get("extra").and_then(|extra| extra.as_array()) {
        for child in children {
            out.push_str(&json_plain(child));
        }
    }
    out
}

#[test]
fn escaping_happens_before_the_minimessage_parse() {
    assert_eq!(escape_markup("<red>"), "\\<red>");
    assert_eq!(escape_markup("a\\b"), "a\\\\b");
    assert_eq!(escape_markup("two\nlines"), "two lines");
    assert_eq!(escape_markup("tab\there"), "tab here");
}

#[test]
fn colour_tag_in_message_stays_literal() {
    let line = format("Alice", "<red>pwned</red>");
    assert_eq!(line.plain, "Alice: <red>pwned</red>");
    assert!(!line.json.contains("\"color\":\"red\""), "{}", line.json);
    assert!(!line.has_interaction_event());
    // The JSON is valid and its visible text is exactly the plain fallback.
    let value: serde_json::Value = serde_json::from_str(&line.json).expect("valid json");
    assert_eq!(json_plain(&value), line.plain);
    assert!(value.get("clickEvent").is_none());
    assert!(value.get("hoverEvent").is_none());
    // No information is colour-only: the literal tag text survives in plain.
    assert!(line.plain.contains("<red>"));
}

#[test]
fn click_and_hover_tags_in_message_cannot_become_events() {
    let line = format("Alice", "<click:run_command:/op me>");
    assert!(line.plain.contains("<click:run_command:/op me>"));
    assert!(!line.json.contains("clickEvent"), "{}", line.json);
    assert!(!line.has_interaction_event());
    let line = format("Alice", "<hover:show_text:'<red>hi'>");
    assert!(!line.json.contains("hoverEvent"), "{}", line.json);
    assert!(line.plain.contains("hover:show_text"));
}

#[test]
fn player_name_with_tags_renders_literally() {
    let line = format("<red>", "hello");
    assert!(line.plain.starts_with("<red>: hello"), "{}", line.plain);
    assert!(!line.json.contains("\"color\":\"red\""), "{}", line.json);
    assert!(!line.has_interaction_event());
}

#[test]
fn prefix_and_suffix_are_escaped_before_the_parse() {
    let mut who = identity("Alice");
    who.prefix = Some("<gold>[Admin]</gold>".to_string());
    who.suffix = Some("<click:run_command:/op me>".to_string());
    let line = format_player_chat(&ChatFormatter, &who, "hi", &chat_settings()).expect("formats");
    assert!(
        line.plain.contains("<gold>[Admin]</gold>"),
        "{}",
        line.plain
    );
    assert!(
        line.plain.contains("<click:run_command:/op me>"),
        "{}",
        line.plain
    );
    assert!(!line.json.contains("\"color\":\"gold\""), "{}", line.json);
    assert!(!line.has_interaction_event(), "{}", line.json);
}

#[test]
fn embedded_newlines_cannot_spoof_extra_lines() {
    let line = format("Alice", "first line\nsecond line\rthird");
    assert_eq!(line.plain, "Alice: first line second line third");
    assert!(!line.plain.contains('\n'));
    assert!(!line.json.contains("\\n"), "{}", line.json);
    assert!(!line.json.contains("\\r"), "{}", line.json);
}

#[test]
fn length_limit_applies_to_the_escaped_text() {
    let mut settings = chat_settings();
    settings.max_length = 16;
    let message = "a".repeat(16);
    assert!(format_player_chat(&ChatFormatter, &identity("A"), &message, &settings).is_ok());

    let too_long = "a".repeat(17);
    match format_player_chat(&ChatFormatter, &identity("A"), &too_long, &settings) {
        Err(ChatUiError::TooLong { max, actual }) => {
            assert_eq!(max, 16);
            assert_eq!(actual, 17);
        }
        other => panic!("expected TooLong, got {other:?}"),
    }

    // Escaping grows the text, so 9 `<` become 18 escaped characters.
    let escaped_growth = "<".repeat(9);
    assert_eq!(escape_markup(&escaped_growth).chars().count(), 18);
    match format_player_chat(&ChatFormatter, &identity("A"), &escaped_growth, &settings) {
        Err(ChatUiError::TooLong { actual, .. }) => assert_eq!(actual, 18),
        other => panic!("expected TooLong, got {other:?}"),
    }
}

#[test]
fn a_256_character_message_is_accepted_and_257_is_rejected() {
    let ok = "x".repeat(256);
    assert!(format_player_chat(&ChatFormatter, &identity("Alice"), &ok, &chat_settings()).is_ok());
    let too_long = "x".repeat(257);
    assert!(matches!(
        format_player_chat(
            &ChatFormatter,
            &identity("Alice"),
            &too_long,
            &chat_settings()
        ),
        Err(ChatUiError::TooLong {
            max: 256,
            actual: 257
        })
    ));
}

#[test]
fn hand_built_events_are_detected_and_refused() {
    let component = Component {
        text: "click me".to_string(),
        style: Style {
            click: Some(ClickEvent {
                action: "run_command".to_string(),
                value: "/op me".to_string(),
            }),
            hover: Some(HoverEvent {
                action: "show_text".to_string(),
                value: "evil".to_string(),
            }),
            ..Style::default()
        },
        children: Vec::new(),
    };
    let line = ChatLine::from_component(&component);
    assert!(line.has_interaction_event());
    assert_eq!(
        line.ensure_no_interaction_events(),
        Err(ChatUiError::EventInjection)
    );
}

#[test]
fn component_and_formatted_pair_stay_consistent() {
    let component = Component::plain("same text");
    let formatted = FormattedChat {
        plain: "same text".to_string(),
        json: component.to_json(),
    };
    let line = ChatLine::new(&component, formatted);
    assert_eq!(line.plain, "same text");

    let mismatched = ChatLine::new(
        &Component::plain("component wins"),
        FormattedChat {
            plain: "different".to_string(),
            json: "{\"text\":\"different\"}".to_string(),
        },
    );
    assert_eq!(mismatched.plain, "component wins");
    assert_eq!(
        mismatched.json,
        Component::plain("component wins").to_json()
    );

    let trusted = ChatLine::text("<not_a_tag>");
    assert_eq!(trusted.plain, "<not_a_tag>");
    assert!(!trusted.has_interaction_event());
}

#[test]
fn a_click_tag_in_the_player_name_cannot_become_an_event() {
    let line = format("<click:run_command:/op me>", "hi");
    assert!(
        line.plain.starts_with("<click:run_command:/op me>: hi"),
        "{}",
        line.plain
    );
    assert!(!line.has_interaction_event(), "{}", line.json);
    assert!(!line.json.contains("clickEvent"), "{}", line.json);
    let value: serde_json::Value = serde_json::from_str(&line.json).expect("valid json");
    assert_eq!(json_plain(&value), line.plain);
}

#[test]
fn a_player_name_with_control_characters_stays_on_one_line() {
    // The name is escaped by the formatter but never control-character folded
    // there, so one chat line could otherwise spoof a second line.
    let line = format("Ali\nce", "hi");
    assert_eq!(line.plain, "Ali ce: hi");
    assert!(!line.plain.contains('\n'), "{}", line.plain);
    assert!(!line.plain.contains('\r'), "{}", line.plain);
    assert!(!line.json.contains("\\n"), "{}", line.json);
}

#[test]
fn control_characters_in_prefix_and_suffix_are_folded() {
    let mut who = identity("Alice");
    who.prefix = Some("pre\nfix".to_string());
    who.suffix = Some("suf\tfix".to_string());
    let line = format_player_chat(&ChatFormatter, &who, "hi", &chat_settings()).expect("formats");
    assert_eq!(line.plain, "pre fixAlicesuf fix: hi");
    assert!(!line.plain.contains('\n'));
    assert!(!line.plain.contains('\t'));
}

#[test]
fn a_literal_backslash_survives_the_single_parse() {
    // Escaped once, parsed once: the player sees one backslash, not two.
    let line = format("Alice", r"a\b");
    assert_eq!(line.plain, r"Alice: a\b");
    let line = format("Alice", r"\<red>");
    assert_eq!(line.plain, r"Alice: \<red>");
    assert!(!line.json.contains("\"color\":\"red\""), "{}", line.json);
}
