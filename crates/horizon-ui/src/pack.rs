//! Resource-pack offer and republish presentation.
//!
//! An offer is only shown when its advertised hash equals the SHA-1 of the
//! pack bytes we would actually serve: a mismatched offer would make every
//! client re-download the pack on every join (or refuse it) and is rejected
//! before it reaches the wire.

use crate::chat::ChatLine;
use crate::proto::{PayloadReader, PayloadWriter, ProtoError};
use horizon_core::config::ResourcePackSettings;
use horizon_customitems::{sha1_hex, PackHost, ResourcePackOffer};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PackUiError {
    #[error("resource packs are disabled by config")]
    Disabled,
    #[error("no resource pack has been published yet")]
    NotPublished,
    #[error("resource pack hash `{0}` is not a 40-character hexadecimal SHA-1")]
    InvalidHash(String),
    #[error("resource pack hash mismatch: offer says {shown}, bytes hash to {actual}")]
    HashMismatch { shown: String, actual: String },
    #[error("resource pack url is empty")]
    EmptyUrl,
}

/// A ready-to-send resource-pack prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackPrompt {
    pub url: String,
    /// Lowercase SHA-1 of the bytes being served.
    pub hash: String,
    /// Prompt text exactly as configured.
    pub prompt: String,
    /// Prompt as a 1.20.1 chat component (literal text, never parsed).
    pub prompt_json: String,
    /// `true` when declining kicks the player.
    pub forced: bool,
    /// Client download behaviour configured for this server.
    pub auto_download: bool,
}

impl PackPrompt {
    /// Builds a prompt from the host's current pack. Returns
    /// [`PackUiError::NotPublished`] before the first publish and
    /// [`PackUiError::HashMismatch`] if the manifest and bytes disagree.
    ///
    /// A republish that lands between the manifest and byte reads surfaces as a
    /// hash mismatch: the prompt is refused rather than showing a stale hash.
    pub fn from_host(host: &PackHost) -> Result<Self, PackUiError> {
        let offer = host.offer().ok_or(PackUiError::NotPublished)?;
        let bytes = host.bytes().ok_or(PackUiError::NotPublished)?;
        Self::from_offer(&offer, &bytes, host.settings())
    }

    /// Validates an offer against the bytes that will be served.
    pub fn from_offer(
        offer: &ResourcePackOffer,
        pack_bytes: &[u8],
        settings: &ResourcePackSettings,
    ) -> Result<Self, PackUiError> {
        if !settings.enabled {
            return Err(PackUiError::Disabled);
        }
        let hash = offer.hash.trim().to_ascii_lowercase();
        if !is_sha1_hex(&hash) {
            return Err(PackUiError::InvalidHash(offer.hash.clone()));
        }
        let actual = sha1_hex(pack_bytes);
        if hash != actual {
            return Err(PackUiError::HashMismatch {
                shown: hash,
                actual,
            });
        }
        let url = offer.url.trim().to_string();
        if url.is_empty() {
            return Err(PackUiError::EmptyUrl);
        }
        let prompt_line = ChatLine::text(offer.prompt.clone());
        Ok(Self {
            url,
            hash,
            prompt: offer.prompt.clone(),
            prompt_json: prompt_line.json,
            forced: offer.forced,
            auto_download: settings.auto_download,
        })
    }
    /// Starts tracking one player's acceptance of this prompt.
    pub fn session(&self) -> PackSession {
        PackSession::offer(self)
    }

    pub fn to_plain(&self) -> String {
        format!(
            "resource pack {} at {} — \"{}\" ({}, auto-download {})",
            self.hash,
            self.url,
            self.prompt,
            if self.forced { "forced" } else { "optional" },
            if self.auto_download { "on" } else { "off" }
        )
    }

    /// Resource Pack payload (`0x40`).
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.url.len() + self.prompt_json.len() + 64);
        writer.string(&self.url);
        writer.string_limited(&self.hash, 40);
        writer.bool(self.forced);
        let has_prompt = !self.prompt.is_empty();
        writer.bool(has_prompt);
        if has_prompt {
            writer.chat(&self.prompt_json);
        }
        writer.into_vec()
    }
}

/// A "the pack changed, please re-accept it" notice naming both hashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRepublish {
    pub old_hash: String,
    pub new_hash: String,
    pub notice: ChatLine,
}

impl PackRepublish {
    pub fn new(old_hash: &str, new_hash: &str) -> Self {
        let notice = ChatLine::text(format!(
            "Resource pack updated: {old_hash} -> {new_hash}. Please re-accept the pack."
        ));
        Self {
            old_hash: old_hash.to_string(),
            new_hash: new_hash.to_string(),
            notice,
        }
    }

    pub fn to_plain(&self) -> String {
        self.notice.to_plain()
    }

    /// System Chat Message payload (`0x64`) for the republish notice.
    pub fn encode_payload(&self) -> Vec<u8> {
        self.notice.encode_payload()
    }
}

fn is_sha1_hex(hash: &str) -> bool {
    hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Result values a 1.20.1 client sends after being offered a resource pack
/// (`Resource Pack` bound to Server, `0x24`, single VarInt enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackResponseStatus {
    /// 0 — the pack was applied.
    SuccessfullyLoaded,
    /// 1 — the player declined the prompt.
    Declined,
    /// 2 — the transfer failed.
    FailedDownload,
    /// 3 — the player accepted and the download is running.
    Accepted,
}

impl PackResponseStatus {
    pub fn id(self) -> i32 {
        match self {
            Self::SuccessfullyLoaded => 0,
            Self::Declined => 1,
            Self::FailedDownload => 2,
            Self::Accepted => 3,
        }
    }

    pub fn from_id(id: i32) -> Option<Self> {
        Some(match id {
            0 => Self::SuccessfullyLoaded,
            1 => Self::Declined,
            2 => Self::FailedDownload,
            3 => Self::Accepted,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SuccessfullyLoaded => "successfully_loaded",
            Self::Declined => "declined",
            Self::FailedDownload => "failed_download",
            Self::Accepted => "accepted",
        }
    }
}

/// Decoded serverbound `Resource Pack` response (`0x24`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackResponse {
    pub status: PackResponseStatus,
}

impl PackResponse {
    pub fn new(status: PackResponseStatus) -> Self {
        Self { status }
    }

    /// Decodes the response payload. Unknown status ids and trailing bytes are
    /// rejected rather than guessed: 763 only defines 0..=3.
    pub fn decode_payload(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut reader = PayloadReader::new(bytes);
        let id = reader.read_var_int()?;
        let status = PackResponseStatus::from_id(id).ok_or(ProtoError::UnknownPackStatus(id))?;
        reader.finish()?;
        Ok(Self { status })
    }

    /// Resource Pack response payload (`0x24`, serverbound).
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(1);
        writer.var_int(self.status.id());
        writer.into_vec()
    }
}

/// Per-player progress through one pack offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackStatus {
    Offered,
    Accepted,
    Downloaded,
    Declined,
    Failed,
}

impl PackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offered => "offered",
            Self::Accepted => "accepted (downloading)",
            Self::Downloaded => "downloaded",
            Self::Declined => "declined",
            Self::Failed => "failed_download",
        }
    }

    /// `true` once the client reports the pack applied.
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Downloaded)
    }

    /// `true` when the player needs a plain-text explanation.
    pub fn is_problem(self) -> bool {
        matches!(self, Self::Declined | Self::Failed)
    }
}

/// What one player has done with the current pack offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackSession {
    /// Hash of the offer this session tracks.
    pub hash: String,
    pub status: PackStatus,
}

impl PackSession {
    /// Starts tracking a freshly sent prompt.
    pub fn offer(prompt: &PackPrompt) -> Self {
        Self {
            hash: prompt.hash.clone(),
            status: PackStatus::Offered,
        }
    }

    /// Applies a client response. `SuccessfullyLoaded` is sticky: a late
    /// `Accepted`/`Declined` cannot unload a pack the client already applied.
    pub fn apply(&mut self, response: PackResponseStatus) -> PackStatus {
        if self.status.is_ready() && response != PackResponseStatus::SuccessfullyLoaded {
            return self.status;
        }
        self.status = match response {
            PackResponseStatus::SuccessfullyLoaded => PackStatus::Downloaded,
            PackResponseStatus::Declined => PackStatus::Declined,
            PackResponseStatus::FailedDownload => PackStatus::Failed,
            PackResponseStatus::Accepted => PackStatus::Accepted,
        };
        self.status
    }

    /// `true` when the served prompt has a new hash (republish), so this
    /// session's acceptance no longer applies.
    pub fn needs_offer(&self, prompt: &PackPrompt) -> bool {
        self.hash != prompt.hash
    }

    /// `true` when a forced prompt was declined for the current hash. Whether
    /// that means a kick is the integrator's policy, not the UI's.
    pub fn declined_forced(&self, prompt: &PackPrompt) -> bool {
        prompt.forced && self.status == PackStatus::Declined && !self.needs_offer(prompt)
    }

    pub fn is_ready(&self) -> bool {
        self.status.is_ready()
    }

    /// Plain-text status naming the exact hash the client is running.
    pub fn status_line(&self) -> ChatLine {
        ChatLine::text(format!(
            "resource pack {}: {}",
            self.hash,
            self.status.as_str()
        ))
    }

    /// Player-facing explanation for a declined or failed pack; `None` while
    /// the offer, download or applied state needs no message.
    pub fn player_notice(&self) -> Option<ChatLine> {
        match self.status {
            PackStatus::Declined => Some(ChatLine::text(
                "Resource pack declined. Custom models may look wrong; accept the pack from the prompt to see them.",
            )),
            PackStatus::Failed => Some(ChatLine::text(
                "Resource pack download failed. Retry from the prompt or contact an operator.",
            )),
            _ => None,
        }
    }
}
