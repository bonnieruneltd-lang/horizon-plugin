//! Resource-pack offer and republish presentation.
//!
//! An offer is only shown when its advertised hash equals the SHA-1 of the
//! pack bytes we would actually serve: a mismatched offer would make every
//! client re-download the pack on every join (or refuse it) and is rejected
//! before it reaches the wire.

use crate::chat::ChatLine;
use crate::proto::PayloadWriter;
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
