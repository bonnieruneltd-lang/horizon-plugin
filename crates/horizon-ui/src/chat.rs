//! Chat and action-bar presentation.
//!
//! Player-controlled text is escaped **before** the single MiniMessage parse in
//! [`horizon_ops::ChatFormatter`]. Escaping covers `<` and `\`, so a player
//! named `<red>` renders the five literal characters instead of turning red,
//! and `<click:run_command:/op me>` can never become a click event.
//!
//! Name, message, prefix and suffix are each escaped exactly once before that
//! single parse. Newlines and other control characters in **all four** are
//! folded to a space, so no field can spoof a second chat line: the name is
//! player text just as much as the message body.

use crate::proto::PayloadWriter;
use horizon_core::config::ChatFormattingSettings;
use horizon_ops::{ChatError, ChatFormatter, ChatIdentity, FormattedChat};
use horizon_text::Component;
use thiserror::Error;

/// A single rendered chat line: the exact JSON sent on the wire plus a plain
/// text fallback that carries the same information without colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLine {
    pub plain: String,
    pub json: String,
    /// `true` renders in the action bar rather than the chat box.
    pub overlay: bool,
}

impl ChatLine {
    /// Combines a component with its formatted wire form. When the two
    /// disagree the component wins for both fields, so JSON and plain text can
    /// never describe different text.
    pub fn new(component: &Component, formatted: FormattedChat) -> Self {
        let component_plain = component.to_plain();
        if component_plain == formatted.plain {
            Self {
                plain: formatted.plain,
                json: formatted.json,
                overlay: false,
            }
        } else {
            Self {
                plain: component_plain,
                json: component.to_json(),
                overlay: false,
            }
        }
    }

    pub fn from_component(component: &Component) -> Self {
        Self {
            plain: component.to_plain(),
            json: component.to_json(),
            overlay: false,
        }
    }

    pub fn from_formatted(formatted: FormattedChat) -> Self {
        Self {
            plain: formatted.plain,
            json: formatted.json,
            overlay: false,
        }
    }

    /// Trusted literal text (server-authored): never parsed as MiniMessage.
    pub fn text(text: impl Into<String>) -> Self {
        Self::from_component(&Component::plain(text))
    }

    /// Plain text fallback. Identical information to [`Self::json`].
    pub fn to_plain(&self) -> String {
        self.plain.clone()
    }

    /// `true` when the JSON carries a click or hover event.
    pub fn has_interaction_event(&self) -> bool {
        self.json.contains("\"clickEvent\"") || self.json.contains("\"hoverEvent\"")
    }

    /// Rejects components that would let player text act as a command link.
    pub fn ensure_no_interaction_events(&self) -> Result<(), ChatUiError> {
        if self.has_interaction_event() {
            return Err(ChatUiError::EventInjection);
        }
        Ok(())
    }

    /// System Chat Message payload (`0x64`): component JSON plus overlay flag.
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.json.len() + 8);
        writer.chat(&self.json);
        writer.bool(self.overlay);
        writer.into_vec()
    }
}

/// Action bar line: the same content as a chat line, sent above the hotbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionBar {
    pub line: ChatLine,
}

impl ActionBar {
    pub fn new(line: ChatLine) -> Self {
        Self { line }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::new(ChatLine::text(text))
    }

    pub fn to_plain(&self) -> String {
        self.line.to_plain()
    }

    /// Set Action Bar Text payload (`0x46`).
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.line.json.len() + 4);
        writer.chat(&self.line.json);
        writer.into_vec()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChatUiError {
    #[error(transparent)]
    Format(#[from] ChatError),
    #[error("message is {actual} characters once escaped, above the {max} limit")]
    TooLong { max: usize, actual: usize },
    #[error("player text produced a click or hover event")]
    EventInjection,
}

/// Escapes player text for a MiniMessage parse: `\` first, then `<`, and folds
/// control characters (including newlines) to a single space.
///
/// The escaped character count is exactly what [`format_player_chat`] compares
/// against `max_length`, so the limit applies to the text the client renders.
pub fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\<"),
            character if character.is_control() => out.push(' '),
            character => out.push(character),
        }
    }
    out
}

/// Renders a player chat line through the permission-driven formatter.
///
/// The message is length-checked **after escaping**, the name and body are
/// escaped by the formatter before its single parse, and the prefix/suffix are
/// escaped here for the same parse. Control characters in the name, the body,
/// the prefix and the suffix are all folded to a space first. The result is
/// rejected if player content somehow produced a click or hover event.
pub fn format_player_chat(
    formatter: &ChatFormatter,
    identity: &ChatIdentity,
    message: &str,
    settings: &ChatFormattingSettings,
) -> Result<ChatLine, ChatUiError> {
    if !settings.enabled {
        return Err(ChatUiError::Format(ChatError::Disabled));
    }
    let escaped_message = escape_markup(message);
    let escaped_len = escaped_message.chars().count();
    if escaped_len > settings.max_length {
        return Err(ChatUiError::TooLong {
            max: settings.max_length,
            actual: escaped_len,
        });
    }
    // ChatFormatter escapes the name and the body itself; it inserts the
    // prefix/suffix verbatim, so those are escaped before the parse. None of
    // the four are control-character folded there, so fold the name here: a
    // newline in a name would otherwise split one line into two.
    let escaped_identity = ChatIdentity {
        name: strip_control_characters(&identity.name),
        prefix: identity.prefix.as_deref().map(escape_markup),
        suffix: identity.suffix.as_deref().map(escape_markup),
    };
    let formatted = formatter.format(
        &escaped_identity,
        &strip_control_characters(message),
        settings,
    )?;
    let line = ChatLine::from_formatted(formatted);
    if !template_has_interaction_events(&settings.format) {
        line.ensure_no_interaction_events()?;
    }
    Ok(line)
}

/// Folds control characters to a space without escaping markup (the formatter
/// escapes the message itself). Matches [`escape_markup`]'s treatment so the
/// length check and the rendered text cannot drift apart.
fn strip_control_characters(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn template_has_interaction_events(template: &str) -> bool {
    let lower = template.to_ascii_lowercase();
    lower.contains("<click") || lower.contains("<hover")
}
