//! HTTP abstraction.
//!
//! [`Http`] is a thin, cheaply-cloneable wrapper around Serenity's HTTP
//! client. It re-exposes the operations most commonly needed by bot code
//! without leaking Serenity types all over the public API.

use serenity::http::Http as SerenityHttp;
use std::sync::Arc;

use crate::error::{ApiError, Result};
use crate::model::{ChannelId, GuildId, Message, UserId};

/// A handle to the Discord HTTP API.
///
/// Cloning is cheap — the inner client is reference-counted.
#[derive(Clone, Debug)]
pub struct Http {
    inner: Arc<SerenityHttp>,
}

impl Http {
    /// Wrap a Serenity HTTP client.
    pub(crate) fn new(inner: Arc<SerenityHttp>) -> Self {
        Self { inner }
    }

    /// Create a standalone HTTP client from a bot token, for
    /// maintenance tools and scripts that do not open a gateway
    /// connection (for example the `clear_commands` example).
    pub fn from_token(token: impl AsRef<str>) -> Self {
        Self {
            inner: Arc::new(SerenityHttp::new(token.as_ref())),
        }
    }

    /// Access the underlying Serenity HTTP client for operations not yet
    /// wrapped here.
    #[inline]
    pub fn serenity(&self) -> &SerenityHttp {
        &self.inner
    }

    // ── Message operations ────────────────────────────────────────────────────

    /// Send a plain-text message to a channel.
    pub async fn send_message(
        &self,
        channel_id: ChannelId,
        content: impl Into<String>,
    ) -> Result<Message> {
        use serenity::builder::CreateMessage;
        let msg = self
            .inner
            .send_message(
                channel_id,
                vec![],
                &CreateMessage::new().content(content.into()),
            )
            .await
            .map_err(ApiError)?;
        Ok(msg)
    }

    /// Delete a message.
    pub async fn delete_message(
        &self,
        channel_id: ChannelId,
        message_id: crate::model::MessageId,
    ) -> Result<()> {
        self.inner
            .delete_message(channel_id, message_id, None)
            .await
            .map_err(ApiError)?;
        Ok(())
    }

    /// Kick a member from a guild.
    pub async fn kick_member(&self, guild_id: GuildId, user_id: UserId) -> Result<()> {
        self.inner
            .kick_member(guild_id, user_id, None)
            .await
            .map_err(ApiError)?;
        Ok(())
    }

    /// Ban a member from a guild.
    pub async fn ban_member(
        &self,
        guild_id: GuildId,
        user_id: UserId,
        delete_message_days: u8,
        reason: Option<&str>,
    ) -> Result<()> {
        self.inner
            .ban_user(guild_id, user_id, delete_message_days, reason)
            .await
            .map_err(ApiError)?;
        Ok(())
    }
}
