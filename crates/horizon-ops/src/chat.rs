use horizon_core::config::ChatFormattingSettings;
use horizon_permissions::PermissionStore;
use horizon_text::MiniMessage;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatIdentity {
    pub name: String,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
}

impl ChatIdentity {
    pub fn from_permissions(
        store: &PermissionStore,
        user: &str,
        now: u64,
        name: &str,
    ) -> Result<Self, ChatError> {
        if store.user(user).is_none() {
            return Err(ChatError::UnknownUser(user.to_string()));
        }
        let prefix = store.prefix(user, now);
        let suffix = store
            .suffixes(user, now)
            .into_iter()
            .next()
            .map(|opt| opt.value);
        Ok(Self {
            name: name.to_string(),
            prefix,
            suffix,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedChat {
    pub plain: String,
    pub json: String,
}

#[derive(Debug, Clone, Default)]
pub struct ChatFormatter;

impl ChatFormatter {
    pub fn format(
        &self,
        identity: &ChatIdentity,
        message: &str,
        settings: &ChatFormattingSettings,
    ) -> Result<FormattedChat, ChatError> {
        if !settings.enabled {
            return Err(ChatError::Disabled);
        }
        if identity.name.is_empty() {
            return Err(ChatError::EmptyName);
        }
        let message_len = message.chars().count();
        if message_len > settings.max_length {
            return Err(ChatError::TooLong {
                max: settings.max_length,
                actual: message_len,
            });
        }
        let name = escape_minimessage(&identity.name);
        let message = escape_minimessage(message);
        let rendered = settings
            .format
            .replace("{prefix}", identity.prefix.as_deref().unwrap_or(""))
            .replace("{name}", &name)
            .replace("{suffix}", identity.suffix.as_deref().unwrap_or(""))
            .replace("{message}", &message);
        let component = MiniMessage::parse(&rendered)
            .map_err(|error| ChatError::InvalidFormat(error.to_string()))?;
        Ok(FormattedChat {
            plain: component.to_plain(),
            json: component.to_json(),
        })
    }
}

fn escape_minimessage(text: &str) -> String {
    text.replace('\\', "\\\\").replace('<', "\\<")
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChatError {
    #[error("chat formatting is disabled by config")]
    Disabled,
    #[error("player name must not be empty")]
    EmptyName,
    #[error("unknown player `{0}`")]
    UnknownUser(String),
    #[error("message too long: {actual} > {max}")]
    TooLong { max: usize, actual: usize },
    #[error("invalid chat format: {0}")]
    InvalidFormat(String),
}
