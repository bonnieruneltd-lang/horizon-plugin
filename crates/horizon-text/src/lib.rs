//! MiniMessage: tags, nesting, reset, named/hex colours, gradients and
//! click/hover events, serialised as a 1.20.1 chat component.
//!
//! Clean-room implementation of the documented MiniMessage syntax. Unknown
//! tags are an error rather than silently dropped text.

use std::fmt::Write as _;

mod parser;

pub use parser::{parse, ParseError};

/// Convenience entry point matching the server-side MiniMessage service.
pub struct MiniMessage;

impl MiniMessage {
    pub fn parse(input: &str) -> Result<Component, ParseError> {
        parse(input)
    }

    pub fn to_json(input: &str) -> Result<String, ParseError> {
        Ok(parse(input)?.to_json())
    }

    pub fn to_plain(input: &str) -> Result<String, ParseError> {
        Ok(parse(input)?.to_plain())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedColor {
    Black,
    DarkBlue,
    DarkGreen,
    DarkAqua,
    DarkRed,
    DarkPurple,
    Gold,
    Gray,
    DarkGray,
    Blue,
    Green,
    Aqua,
    Red,
    LightPurple,
    Yellow,
    White,
}

impl NamedColor {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "black" => Self::Black,
            "dark_blue" => Self::DarkBlue,
            "dark_green" => Self::DarkGreen,
            "dark_aqua" => Self::DarkAqua,
            "dark_red" => Self::DarkRed,
            "dark_purple" => Self::DarkPurple,
            "gold" => Self::Gold,
            "gray" | "grey" => Self::Gray,
            "dark_gray" | "dark_grey" => Self::DarkGray,
            "blue" => Self::Blue,
            "green" => Self::Green,
            "aqua" => Self::Aqua,
            "red" => Self::Red,
            "light_purple" => Self::LightPurple,
            "yellow" => Self::Yellow,
            "white" => Self::White,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::DarkBlue => "dark_blue",
            Self::DarkGreen => "dark_green",
            Self::DarkAqua => "dark_aqua",
            Self::DarkRed => "dark_red",
            Self::DarkPurple => "dark_purple",
            Self::Gold => "gold",
            Self::Gray => "gray",
            Self::DarkGray => "dark_gray",
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Aqua => "aqua",
            Self::Red => "red",
            Self::LightPurple => "light_purple",
            Self::Yellow => "yellow",
            Self::White => "white",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Named(NamedColor),
    Rgb(u8, u8, u8),
}

impl Color {
    pub fn parse(value: &str) -> Option<Self> {
        if let Some(hex) = value.strip_prefix('#') {
            if hex.len() == 6 {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                return Some(Self::Rgb(r, g, b));
            }
            return None;
        }
        NamedColor::parse(value).map(Self::Named)
    }

    pub fn to_json(self) -> String {
        match self {
            Color::Named(name) => format!("\"{}\"", name.as_str()),
            Color::Rgb(r, g, b) => format!("\"#{r:02x}{g:02x}{b:02x}\""),
        }
    }

    fn lerp(self, other: Color, index: usize, count: usize) -> Color {
        let (r1, g1, b1) = self.rgb();
        let (r2, g2, b2) = other.rgb();
        if count <= 1 {
            return self;
        }
        let denom = (count - 1) as u32;
        let i = index as u32;
        let mix = |a: u8, b: u8| -> u8 {
            (((a as u32) * (denom - i) + (b as u32) * i + denom / 2) / denom) as u8
        };
        Color::Rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2))
    }

    fn rgb(self) -> (u8, u8, u8) {
        match self {
            Color::Named(named) => match named {
                NamedColor::Black => (0x00, 0x00, 0x00),
                NamedColor::DarkBlue => (0x00, 0x00, 0xAA),
                NamedColor::DarkGreen => (0x00, 0xAA, 0x00),
                NamedColor::DarkAqua => (0x00, 0xAA, 0xAA),
                NamedColor::DarkRed => (0xAA, 0x00, 0x00),
                NamedColor::DarkPurple => (0xAA, 0x00, 0xAA),
                NamedColor::Gold => (0xFF, 0xAA, 0x00),
                NamedColor::Gray => (0xAA, 0xAA, 0xAA),
                NamedColor::DarkGray => (0x55, 0x55, 0x55),
                NamedColor::Blue => (0x55, 0x55, 0xFF),
                NamedColor::Green => (0x55, 0xFF, 0x55),
                NamedColor::Aqua => (0x55, 0xFF, 0xFF),
                NamedColor::Red => (0xFF, 0x55, 0x55),
                NamedColor::LightPurple => (0xFF, 0x55, 0xFF),
                NamedColor::Yellow => (0xFF, 0xFF, 0x55),
                NamedColor::White => (0xFF, 0xFF, 0xFF),
            },
            Color::Rgb(r, g, b) => (r, g, b),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickEvent {
    pub action: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverEvent {
    pub action: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Style {
    pub color: Option<Color>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underlined: Option<bool>,
    pub strikethrough: Option<bool>,
    pub obfuscated: Option<bool>,
    pub click: Option<ClickEvent>,
    pub hover: Option<HoverEvent>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Component {
    pub text: String,
    pub style: Style,
    pub children: Vec<Component>,
}

impl Component {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Concatenated visible text, without formatting.
    pub fn to_plain(&self) -> String {
        let mut out = String::new();
        self.collect_plain(&mut out);
        out
    }

    fn collect_plain(&self, out: &mut String) {
        out.push_str(&self.text);
        for child in &self.children {
            child.collect_plain(out);
        }
    }

    /// Minecraft 1.20.1 chat component JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    fn write_json(&self, out: &mut String) {
        out.push('{');
        let _ = write!(out, "\"text\":{}", json_string(&self.text));
        self.style.write_json(out);
        if !self.children.is_empty() {
            out.push_str(",\"extra\":[");
            for (i, child) in self.children.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                child.write_json(out);
            }
            out.push(']');
        }
        out.push('}');
    }
}

impl Style {
    fn write_json(&self, out: &mut String) {
        if let Some(color) = self.color {
            let _ = write!(out, ",\"color\":{}", color.to_json());
        }
        if let Some(value) = self.bold {
            let _ = write!(out, ",\"bold\":{value}");
        }
        if let Some(value) = self.italic {
            let _ = write!(out, ",\"italic\":{value}");
        }
        if let Some(value) = self.underlined {
            let _ = write!(out, ",\"underlined\":{value}");
        }
        if let Some(value) = self.strikethrough {
            let _ = write!(out, ",\"strikethrough\":{value}");
        }
        if let Some(value) = self.obfuscated {
            let _ = write!(out, ",\"obfuscated\":{value}");
        }
        if let Some(click) = &self.click {
            let _ = write!(
                out,
                ",\"clickEvent\":{{\"action\":{},\"value\":{}}}",
                json_string(&click.action),
                json_string(&click.value)
            );
        }
        if let Some(hover) = &self.hover {
            if hover.action == "show_text" {
                let _ = write!(
                    out,
                    ",\"hoverEvent\":{{\"action\":\"show_text\",\"contents\":{{\"text\":{}}}}}",
                    json_string(&hover.value)
                );
            } else {
                let _ = write!(
                    out,
                    ",\"hoverEvent\":{{\"action\":{},\"contents\":{}}}",
                    json_string(&hover.action),
                    json_string(&hover.value)
                );
            }
        }
    }
}

pub(crate) fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
