use horizon_text::{parse, Color, MiniMessage, NamedColor, ParseError};

#[test]
fn plain_text_and_newline_tags() {
    let component = parse("hello <newline>world").unwrap();
    assert_eq!(component.to_plain(), "hello \nworld");
    assert_eq!(MiniMessage::to_plain("plain").unwrap(), "plain");
}

#[test]
fn named_colours_and_nested_styles_serialise_to_json() {
    let component = parse("<red><bold>Danger</bold></red>").unwrap();
    assert_eq!(component.to_plain(), "Danger");
    let json = component.to_json();
    assert!(json.contains("\"color\":\"red\""), "{json}");
    assert!(json.contains("\"bold\":true"), "{json}");
    assert!(json.contains("\"text\":\"Danger\""), "{json}");
}

#[test]
fn hex_colours_and_colour_alias_tags() {
    let component = parse("<#12ab34>ok</#12ab34> <colour:blue>sea</colour>").unwrap();
    let json = component.to_json();
    assert!(json.contains("\"color\":\"#12ab34\""), "{json}");
    assert!(json.contains("\"color\":\"blue\""), "{json}");
    assert_eq!(Color::parse("#ff0000"), Some(Color::Rgb(255, 0, 0)));
    assert_eq!(Color::parse("grey"), Some(Color::Named(NamedColor::Gray)));
    assert_eq!(Color::parse("no_such_colour"), None);
}

#[test]
fn gradients_are_per_character_and_clamped_to_the_stops() {
    let component = parse("<gradient:#000000:#ffffff>abc</gradient>").unwrap();
    assert_eq!(component.to_plain(), "abc");
    assert_eq!(component.children.len(), 3);
    let colors: Vec<Color> = component
        .children
        .iter()
        .map(|c| c.style.color.unwrap())
        .collect();
    assert_eq!(
        colors,
        vec![
            Color::Rgb(0, 0, 0),
            Color::Rgb(128, 128, 128),
            Color::Rgb(255, 255, 255)
        ]
    );

    // A single character takes the start colour.
    let single = parse("<gradient:red:blue>x</gradient>").unwrap();
    assert_eq!(
        single.children[0].style.color,
        Some(Color::Named(NamedColor::Red))
    );
}

#[test]
fn click_and_hover_events_are_emitted() {
    let json = MiniMessage::to_json(
        "<click:run_command:'/spawn {player}'><hover:show_text:'Click me'>Go</hover></click>",
    )
    .unwrap();
    assert!(
        json.contains("\"clickEvent\":{\"action\":\"run_command\",\"value\":\"/spawn {player}\"}"),
        "{json}"
    );
    assert!(
        json.contains(
            "\"hoverEvent\":{\"action\":\"show_text\",\"contents\":{\"text\":\"Click me\"}}"
        ),
        "{json}"
    );
    assert!(json.contains("\"text\":\"Go\""), "{json}");
}

#[test]
fn escapes_produce_literal_angle_brackets_and_backslashes() {
    let component = parse(r"\<red>not red \\ tag").unwrap();
    assert_eq!(component.to_plain(), "<red>not red \\ tag");
    let json = component.to_json();
    assert!(!json.contains("\"color\""), "{json}");
}

#[test]
fn reset_restores_defaults_for_following_text() {
    let component = parse("<red>a<reset>b</red>").unwrap();
    assert_eq!(component.to_plain(), "ab");
    let a = &component.children[0];
    let b = &component.children[1];
    assert_eq!(a.style.color, Some(Color::Named(NamedColor::Red)));
    assert_eq!(b.style.color, None, "reset must clear inherited colour");
}

#[test]
fn style_false_negation_and_self_closing_tags() {
    assert!(matches!(
        parse("<bold:false>b"),
        Err(ParseError::UnclosedTag(_))
    ));
    let closed = parse("<bold>a<bold:false>b</bold:false>c</bold>").unwrap();
    assert_eq!(closed.to_plain(), "abc");
    let states: Vec<Option<bool>> = closed.children.iter().map(|c| c.style.bold).collect();
    assert_eq!(states, vec![Some(true), Some(false), Some(true)]);
}

#[test]
fn unknown_unclosed_and_mismatched_tags_are_errors() {
    assert!(matches!(
        parse("<not_a_tag>x"),
        Err(ParseError::UnknownTag(_))
    ));
    assert!(matches!(parse("<red>x"), Err(ParseError::UnclosedTag(name)) if name == "red"));
    assert!(matches!(
        parse("<red>x</bold>"),
        Err(ParseError::UnexpectedClosing(_))
    ));
    assert!(matches!(
        parse("</red>"),
        Err(ParseError::UnexpectedClosing(_))
    ));
    assert!(matches!(
        parse("<gradient:red>x</gradient>"),
        Err(ParseError::InvalidTag { .. })
    ));
}

#[test]
fn quoted_arguments_may_contain_colons_and_angle_brackets() {
    let component =
        parse("<click:open_url:'https://example.com/a:b?q=<x>'><red>link</red></click>").unwrap();
    let json = component.to_json();
    assert!(
        json.contains("\"value\":\"https://example.com/a:b?q=<x>\""),
        "{json}"
    );
}

#[test]
fn aliases_normalise_to_the_same_style() {
    let alias = parse("<b><em><u><st><obf>text</obf></st></u></em></b>").unwrap();
    let long = parse(
        "<bold><italic><underlined><strikethrough><obfuscated>text</obfuscated></strikethrough></underlined></italic></bold>",
    )
    .unwrap();
    assert_eq!(alias.to_json(), long.to_json());
    let child = &alias.children[0];
    assert_eq!(child.style.bold, Some(true));
    assert_eq!(child.style.italic, Some(true));
    assert_eq!(child.style.underlined, Some(true));
    assert_eq!(child.style.strikethrough, Some(true));
    assert_eq!(child.style.obfuscated, Some(true));
}

#[test]
fn json_escapes_quotes_and_control_characters() {
    let component = parse("a\"b\\\\c\t<newline>").unwrap();
    let json = component.to_json();
    assert!(json.contains(r#"a\"b\\c\t"#), "{json}");
    assert!(json.contains(r#""text":"\n""#), "{json}");
}
