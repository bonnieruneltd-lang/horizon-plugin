use crate::{ClickEvent, Color, Component, HoverEvent, Style};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("unclosed tag `<{0}>`")]
    UnclosedTag(String),
    #[error("closing tag `</{0}>` does not match the open tag")]
    UnexpectedClosing(String),
    #[error("unknown tag `<{0}>`")]
    UnknownTag(String),
    #[error("invalid tag `<{tag}>`: {reason}")]
    InvalidTag { tag: String, reason: String },
    #[error("unclosed quote in tag")]
    UnclosedQuote,
    #[error("trailing escape character")]
    TrailingEscape,
    #[error("empty tag")]
    EmptyTag,
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Text(String),
    Element(Tag, Vec<Node>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tag {
    Color(Color),
    Style(StyleKey, bool),
    Reset,
    Gradient(Color, Color),
    Click(ClickEvent),
    Hover(HoverEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StyleKey {
    Bold,
    Italic,
    Underlined,
    Strikethrough,
    Obfuscated,
}

struct Frame {
    name: String,
    tag: Tag,
    children: Vec<Node>,
}

struct TagSpec {
    name: String,
    args: Vec<String>,
    closing: bool,
    self_closing: bool,
}

/// Parses a MiniMessage string into a chat component tree.
pub fn parse(input: &str) -> Result<Component, ParseError> {
    let mut root: Vec<Node> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut text = String::new();
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(next) => text.push(next),
                None => return Err(ParseError::TrailingEscape),
            },
            '<' => {
                if !text.is_empty() {
                    push_text(&mut root, &mut stack, std::mem::take(&mut text));
                }
                let raw = read_tag(&mut chars)?;
                let spec = parse_spec(&raw)?;
                if !spec.closing && matches!(spec.name.as_str(), "newline" | "br") {
                    text.push('\n');
                    continue;
                }
                if spec.closing {
                    let frame = stack
                        .pop()
                        .ok_or_else(|| ParseError::UnexpectedClosing(spec.name.clone()))?;
                    if !closing_matches(&spec.name, &frame) {
                        return Err(ParseError::UnexpectedClosing(format!(
                            "{} (open: {})",
                            spec.name, frame.name
                        )));
                    }
                    push_node(
                        &mut root,
                        &mut stack,
                        Node::Element(frame.tag, frame.children),
                    );
                } else {
                    let tag = build_tag(&spec)?;
                    match tag {
                        Tag::Reset => {
                            push_node(&mut root, &mut stack, Node::Element(tag, Vec::new()));
                        }
                        Tag::Click(_) | Tag::Hover(_) => stack.push(Frame {
                            name: spec.name,
                            tag,
                            children: Vec::new(),
                        }),
                        _ => {
                            if spec.self_closing {
                                push_node(&mut root, &mut stack, Node::Element(tag, Vec::new()));
                            } else {
                                stack.push(Frame {
                                    name: spec.name,
                                    tag,
                                    children: Vec::new(),
                                });
                            }
                        }
                    }
                }
            }
            c => text.push(c),
        }
    }

    if let Some(frame) = stack.last() {
        return Err(ParseError::UnclosedTag(frame.name.clone()));
    }
    if !text.is_empty() {
        root.push(Node::Text(text));
    }
    Ok(render(&root))
}

fn push_text(root: &mut Vec<Node>, stack: &mut [Frame], text: String) {
    if let Some(frame) = stack.last_mut() {
        frame.children.push(Node::Text(text));
    } else {
        root.push(Node::Text(text));
    }
}

fn push_node(root: &mut Vec<Node>, stack: &mut [Frame], node: Node) {
    if let Some(frame) = stack.last_mut() {
        frame.children.push(node);
    } else {
        root.push(node);
    }
}

fn closing_matches(name: &str, frame: &Frame) -> bool {
    if name == frame.name {
        return true;
    }
    matches!(frame.tag, Tag::Color(_)) && matches!(name, "color" | "colour" | "c")
}

fn read_tag(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, ParseError> {
    let mut raw = String::new();
    let mut quote = false;
    for c in chars.by_ref() {
        match c {
            '\'' => {
                quote = !quote;
                raw.push(c);
            }
            '>' if !quote => return Ok(raw),
            c => raw.push(c),
        }
    }
    if quote {
        Err(ParseError::UnclosedQuote)
    } else {
        Err(ParseError::EmptyTag)
    }
}

fn parse_spec(raw: &str) -> Result<TagSpec, ParseError> {
    if raw.trim().is_empty() {
        return Err(ParseError::EmptyTag);
    }
    if let Some(name) = raw.strip_prefix('/') {
        // A closing tag may repeat arguments (`</bold:false>`); only the name
        // is significant for matching.
        let name = name
            .split(':')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if name.is_empty() {
            return Err(ParseError::EmptyTag);
        }
        return Ok(TagSpec {
            name,
            args: Vec::new(),
            closing: true,
            self_closing: false,
        });
    }
    let mut body = raw.trim();
    let self_closing = body.ends_with('/');
    if self_closing {
        body = body[..body.len() - 1].trim_end();
    }
    let mut parts = split_args(body)?;
    if parts.is_empty() || parts[0].is_empty() {
        return Err(ParseError::EmptyTag);
    }
    let name = parts.remove(0).to_ascii_lowercase();
    Ok(TagSpec {
        name,
        args: parts,
        closing: false,
        self_closing,
    })
}

fn split_args(body: &str) -> Result<Vec<String>, ParseError> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote = false;
    let mut escaped = false;
    for c in body.chars() {
        if escaped {
            current.push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' if quote => escaped = true,
            '\'' => quote = !quote,
            ':' if !quote => out.push(std::mem::take(&mut current)),
            c => current.push(c),
        }
    }
    if quote {
        return Err(ParseError::UnclosedQuote);
    }
    out.push(current);
    Ok(out)
}

fn build_tag(spec: &TagSpec) -> Result<Tag, ParseError> {
    let name = spec.name.as_str();
    let invalid = |reason: &str| ParseError::InvalidTag {
        tag: spec.name.clone(),
        reason: reason.to_string(),
    };
    let style = |key: StyleKey| -> Result<Tag, ParseError> {
        let value = match spec.args.first().map(|v| v.to_ascii_lowercase()).as_deref() {
            None | Some("true") => true,
            Some("false") => false,
            Some(other) => return Err(invalid(&format!("expected true/false, got {other}"))),
        };
        Ok(Tag::Style(key, value))
    };
    match name {
        "bold" | "b" => style(StyleKey::Bold),
        "italic" | "em" => style(StyleKey::Italic),
        "underlined" | "u" => style(StyleKey::Underlined),
        "strikethrough" | "st" => style(StyleKey::Strikethrough),
        "obfuscated" | "obf" => style(StyleKey::Obfuscated),
        "reset" | "r" => Ok(Tag::Reset),
        "color" | "colour" | "c" => {
            let value = spec
                .args
                .first()
                .ok_or_else(|| invalid("colour requires a value"))?;
            let color = Color::parse(value).ok_or_else(|| invalid("unknown colour"))?;
            Ok(Tag::Color(color))
        }
        "gradient" => {
            if spec.args.len() != 2 {
                return Err(invalid("gradient requires two colours"));
            }
            let start =
                Color::parse(&spec.args[0]).ok_or_else(|| invalid("unknown start colour"))?;
            let end = Color::parse(&spec.args[1]).ok_or_else(|| invalid("unknown end colour"))?;
            Ok(Tag::Gradient(start, end))
        }
        "click" => {
            let action = spec
                .args
                .first()
                .map(|a| a.to_ascii_lowercase())
                .ok_or_else(|| invalid("click requires an action"))?;
            if !matches!(
                action.as_str(),
                "open_url"
                    | "run_command"
                    | "suggest_command"
                    | "copy_to_clipboard"
                    | "change_page"
            ) {
                return Err(invalid("unknown click action"));
            }
            let value = spec
                .args
                .get(1)
                .ok_or_else(|| invalid("click requires a value"))?;
            Ok(Tag::Click(ClickEvent {
                action,
                value: value.clone(),
            }))
        }
        "hover" => {
            let action = spec
                .args
                .first()
                .map(|a| a.to_ascii_lowercase())
                .ok_or_else(|| invalid("hover requires an action"))?;
            if !matches!(action.as_str(), "show_text" | "show_item" | "show_entity") {
                return Err(invalid("unknown hover action"));
            }
            let value = spec
                .args
                .get(1)
                .ok_or_else(|| invalid("hover requires a value"))?;
            Ok(Tag::Hover(HoverEvent {
                action,
                value: value.clone(),
            }))
        }
        other => match Color::parse(other) {
            Some(color) => Ok(Tag::Color(color)),
            None => Err(ParseError::UnknownTag(spec.name.clone())),
        },
    }
}

struct GradientCursor {
    start: Color,
    end: Color,
    total: usize,
    index: usize,
}

fn count_chars(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Text(text) => text.chars().count(),
            Node::Element(_, children) => count_chars(children),
        })
        .sum()
}

fn render(nodes: &[Node]) -> Component {
    let mut children = Vec::new();
    let mut style = Style::default();
    let mut gradient = None;
    render_nodes(nodes, &mut style, &mut children, &mut gradient);
    Component {
        text: String::new(),
        style: Style::default(),
        children,
    }
}

fn render_nodes(
    nodes: &[Node],
    style: &mut Style,
    out: &mut Vec<Component>,
    gradient: &mut Option<GradientCursor>,
) {
    for node in nodes {
        match node {
            Node::Text(text) => push_rendered_text(text, style, out, gradient),
            Node::Element(tag, children) => match tag {
                Tag::Color(color) => {
                    let saved = style.color;
                    style.color = Some(*color);
                    render_nodes(children, style, out, gradient);
                    style.color = saved;
                }
                Tag::Style(key, value) => {
                    let saved = set_style(style, *key, Some(*value));
                    render_nodes(children, style, out, gradient);
                    set_style(style, *key, saved);
                }
                Tag::Reset => {
                    // Reset applies to everything that follows until the
                    // enclosing tag closes; it does not restore itself.
                    *style = Style::default();
                    render_nodes(children, style, out, gradient);
                }
                Tag::Click(event) => {
                    let saved = style.click.replace(event.clone());
                    render_nodes(children, style, out, gradient);
                    style.click = saved;
                }
                Tag::Hover(event) => {
                    let saved = style.hover.replace(event.clone());
                    render_nodes(children, style, out, gradient);
                    style.hover = saved;
                }
                Tag::Gradient(start, end) => {
                    let saved = gradient.take();
                    let total = count_chars(children);
                    *gradient = Some(GradientCursor {
                        start: *start,
                        end: *end,
                        total,
                        index: 0,
                    });
                    render_nodes(children, style, out, gradient);
                    *gradient = saved;
                }
            },
        }
    }
}

fn set_style(style: &mut Style, key: StyleKey, value: Option<bool>) -> Option<bool> {
    let slot = match key {
        StyleKey::Bold => &mut style.bold,
        StyleKey::Italic => &mut style.italic,
        StyleKey::Underlined => &mut style.underlined,
        StyleKey::Strikethrough => &mut style.strikethrough,
        StyleKey::Obfuscated => &mut style.obfuscated,
    };
    std::mem::replace(slot, value)
}

fn push_rendered_text(
    text: &str,
    style: &Style,
    out: &mut Vec<Component>,
    gradient: &mut Option<GradientCursor>,
) {
    if let Some(cursor) = gradient {
        for c in text.chars() {
            let mut char_style = style.clone();
            char_style.color = Some(cursor.start.lerp(cursor.end, cursor.index, cursor.total));
            cursor.index += 1;
            out.push(Component {
                text: c.to_string(),
                style: char_style,
                children: Vec::new(),
            });
        }
    } else if !text.is_empty() {
        out.push(Component {
            text: text.to_string(),
            style: style.clone(),
            children: Vec::new(),
        });
    }
}
