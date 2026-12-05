//! Context for application command invocations.
//!
//! [`AppCommandContext`] mirrors `discord.py`'s `discord.Interaction` for
//! slash commands and wraps [`crate::interaction::AppCommandInteraction`].

use std::sync::Arc;

use crate::client::BotState;
use crate::error::Result;
use crate::interaction::AppCommandInteraction;
use crate::model::{ChannelId, GuildId, Message, User};

/// Context passed to every slash command handler.
///
/// Wraps an [`AppCommandInteraction`] with framework-level conveniences.
pub struct AppCommandContext {
    pub(crate) interaction: AppCommandInteraction,
    pub(crate) state: Arc<BotState>,
}

impl AppCommandContext {
    /// Wrap an application-command interaction with the shared framework state.
    pub fn new(interaction: AppCommandInteraction, state: Arc<BotState>) -> Self {
        Self { interaction, state }
    }

    // ── Identity ───────────────────────────────────────────────────────────────

    /// The user who invoked the command.
    pub fn user(&self) -> &User {
        self.interaction.user()
    }

    /// The guild this was invoked in, if any.
    pub fn guild_id(&self) -> Option<GuildId> {
        self.interaction.guild_id()
    }

    /// The channel the command was invoked in.
    pub fn channel_id(&self) -> ChannelId {
        self.interaction.channel_id()
    }

    /// The slash command name.
    pub fn command_name(&self) -> &str {
        self.interaction.command_name()
    }

    // ── Responding ────────────────────────────────────────────────────────────

    /// Send a response (or ephemeral if desired).
    pub async fn send(&self, content: impl Into<String>) -> Result<()> {
        self.interaction.respond(content).await
    }

    /// Send an ephemeral response.
    pub async fn send_ephemeral(&self, content: impl Into<String>) -> Result<()> {
        self.interaction.respond_ephemeral(content).await
    }

    /// Send a follow-up message.
    pub async fn followup(&self, content: impl Into<String>) -> Result<Message> {
        self.interaction.followup(content).await
    }

    /// Defer the response (shows loading state).
    pub async fn defer(&self) -> Result<()> {
        self.interaction.defer().await
    }

    // ── Framework access ──────────────────────────────────────────────────────

    /// Shared bot state.
    pub fn state(&self) -> &Arc<BotState> {
        &self.state
    }

    /// HTTP client.
    pub fn http(&self) -> &crate::http::Http {
        &self.state.http
    }

    /// Object cache.
    pub fn cache(&self) -> &crate::cache::Cache {
        &self.state.cache
    }
}
