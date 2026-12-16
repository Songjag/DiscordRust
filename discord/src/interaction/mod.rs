//! Interaction abstraction.
//!
//! Discord interactions (slash commands, buttons, selects, modals) all arrive
//! through the same gateway event. This module wraps the raw Serenity
//! interaction types behind a cleaner, more ergonomic API inspired by
//! `discord.py`'s `discord.Interaction`.
//!
//! The key design rule: the first response can only be sent once. Subsequent
//! messages must use the follow-up mechanism. This module makes that
//! constraint explicit in the type system.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serenity::builder::{
    CreateInteractionResponse, CreateInteractionResponseFollowup, CreateInteractionResponseMessage,
    EditInteractionResponse,
};
use serenity::model::application::{CommandInteraction, ComponentInteraction, ModalInteraction};
use serenity::model::id::{ChannelId, GuildId};
use serenity::model::user::User;

use crate::error::{ApiError, Error, Result};

/// Internal common transport used by the unified command/component/modal Context.
#[derive(Clone)]
pub(crate) enum ContextInteraction {
    Command(Arc<CommandInteraction>),
    Component(Arc<ComponentInteraction>),
    Modal(Arc<ModalInteraction>),
}

macro_rules! interaction_call {
    ($self:expr, $method:ident($($arg:expr),* $(,)?)) => {
        match $self {
            ContextInteraction::Command(i) => i.$method($($arg),*).await,
            ContextInteraction::Component(i) => i.$method($($arg),*).await,
            ContextInteraction::Modal(i) => i.$method($($arg),*).await,
        }.map_err(ApiError).map_err(Error::from)
    };
}

impl ContextInteraction {
    pub(crate) fn id(&self) -> serenity::model::id::InteractionId {
        match self {
            Self::Command(i) => i.id,
            Self::Component(i) => i.id,
            Self::Modal(i) => i.id,
        }
    }

    /// Interaction token for raw response transport. Never log this value.
    pub(crate) fn token(&self) -> &str {
        match self {
            Self::Command(i) => &i.token,
            Self::Component(i) => &i.token,
            Self::Modal(i) => &i.token,
        }
    }

    pub(crate) fn attachment_size_limit(&self) -> u32 {
        match self {
            Self::Command(i) => i.attachment_size_limit,
            Self::Component(i) => i.attachment_size_limit,
            Self::Modal(i) => i.attachment_size_limit,
        }
    }

    pub(crate) fn user(&self) -> &User {
        match self {
            Self::Command(i) => &i.user,
            Self::Component(i) => &i.user,
            Self::Modal(i) => &i.user,
        }
    }
    pub(crate) fn guild_id(&self) -> Option<GuildId> {
        match self {
            Self::Command(i) => i.guild_id,
            Self::Component(i) => i.guild_id,
            Self::Modal(i) => i.guild_id,
        }
    }
    pub(crate) fn channel_id(&self) -> ChannelId {
        match self {
            Self::Command(i) => i.channel_id,
            Self::Component(i) => i.channel_id,
            Self::Modal(i) => i.channel_id,
        }
    }
    pub(crate) fn member(&self) -> Option<&serenity::model::guild::Member> {
        match self {
            Self::Command(i) => i.member.as_deref(),
            Self::Component(i) => i.member.as_ref(),
            Self::Modal(i) => i.member.as_ref(),
        }
    }
    pub(crate) async fn create_response(
        &self,
        http: &serenity::http::Http,
        response: CreateInteractionResponse,
    ) -> Result<()> {
        interaction_call!(self, create_response(http, response))
    }
    pub(crate) async fn get_response(
        &self,
        http: &serenity::http::Http,
    ) -> Result<serenity::model::channel::Message> {
        interaction_call!(self, get_response(http))
    }
    pub(crate) async fn create_followup(
        &self,
        http: &serenity::http::Http,
        response: CreateInteractionResponseFollowup,
    ) -> Result<serenity::model::channel::Message> {
        interaction_call!(self, create_followup(http, response))
    }
    /// Complete a deferred channel response with a poll using PATCH @original.
    /// The typed edit builder in Serenity 0.12.5 does not expose poll yet.
    pub(crate) async fn complete_deferred_poll(
        &self,
        http: &serenity::http::Http,
        poll: &serenity::builder::CreatePoll<serenity::builder::create_poll::Ready>,
    ) -> Result<serenity::model::channel::Message> {
        let token = match self {
            Self::Command(i) => &i.token,
            Self::Component(i) => &i.token,
            Self::Modal(i) => &i.token,
        };
        let payload = serenity::json::json!({ "poll": poll });
        http.edit_original_interaction_response(token, &payload, Vec::new())
            .await
            .map_err(ApiError)
            .map_err(Error::from)
    }

    pub(crate) async fn clear_components(
        &self,
        http: &serenity::http::Http,
        message_id: serenity::model::id::MessageId,
    ) -> Result<serenity::model::channel::Message> {
        let response = CreateInteractionResponseFollowup::new().components(Vec::new());
        interaction_call!(self, edit_followup(http, message_id, response))
    }
}

// ── Response tracking ─────────────────────────────────────────────────────────

/// Tracks whether the initial interaction response has been sent.
///
/// Discord only allows one initial response per interaction. After that,
/// callers must use a follow-up webhook.
#[derive(Clone, Debug, Default)]
pub struct ResponseState {
    responded: Arc<AtomicBool>,
}

impl ResponseState {
    /// Create response state for an interaction that has not yet been acknowledged.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if the initial response has already been sent.
    pub fn has_responded(&self) -> bool {
        self.responded.load(Ordering::SeqCst)
    }

    /// Mark the interaction as responded.
    pub(crate) fn mark_responded(&self) {
        self.responded.store(true, Ordering::SeqCst);
    }
}

// ── Application command interaction ──────────────────────────────────────────

/// A wrapper around a slash-command interaction.
///
/// Analogous to `discord.Interaction` when triggered by an application command.
pub struct AppCommandInteraction {
    pub(crate) inner: CommandInteraction,
    pub(crate) ctx: serenity::client::Context,
    response_state: ResponseState,
}

impl AppCommandInteraction {
    /// Wrap a raw Serenity command interaction and its gateway context.
    pub fn new(inner: CommandInteraction, ctx: serenity::client::Context) -> Self {
        Self {
            inner,
            ctx,
            response_state: ResponseState::new(),
        }
    }

    // ── Identity ───────────────────────────────────────────────────────────────

    /// The user who triggered the interaction.
    pub fn user(&self) -> &User {
        &self.inner.user
    }

    /// The guild this interaction was triggered in, if any.
    pub fn guild_id(&self) -> Option<GuildId> {
        self.inner.guild_id
    }

    /// The channel the interaction was triggered in.
    pub fn channel_id(&self) -> ChannelId {
        self.inner.channel_id
    }

    /// The name of the command that was invoked.
    pub fn command_name(&self) -> &str {
        &self.inner.data.name
    }

    // ── Responding ────────────────────────────────────────────────────────────

    /// Send the initial response message.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Other`] if the initial response has already been sent.
    /// Use [`Self::followup`] for subsequent messages.
    pub async fn respond(&self, content: impl Into<String>) -> Result<()> {
        if self.response_state.has_responded() {
            return Err(Error::other(
                "interaction already responded — use followup()",
            ));
        }

        let response = CreateInteractionResponse::Message(
            CreateInteractionResponseMessage::new().content(content.into()),
        );
        self.inner
            .create_response(&self.ctx.http, response)
            .await
            .map_err(ApiError)?;

        self.response_state.mark_responded();
        Ok(())
    }

    /// Send an ephemeral (only-visible-to-invoker) initial response.
    pub async fn respond_ephemeral(&self, content: impl Into<String>) -> Result<()> {
        if self.response_state.has_responded() {
            return Err(Error::other(
                "interaction already responded — use followup()",
            ));
        }

        use serenity::model::application::InteractionResponseFlags;
        let response = CreateInteractionResponse::Message(
            CreateInteractionResponseMessage::new()
                .content(content.into())
                .flags(InteractionResponseFlags::EPHEMERAL),
        );
        self.inner
            .create_response(&self.ctx.http, response)
            .await
            .map_err(ApiError)?;

        self.response_state.mark_responded();
        Ok(())
    }

    /// Send a follow-up message after the initial response.
    pub async fn followup(
        &self,
        content: impl Into<String>,
    ) -> Result<serenity::model::channel::Message> {
        let msg = self
            .inner
            .create_followup(
                &self.ctx.http,
                CreateInteractionResponseFollowup::new().content(content.into()),
            )
            .await
            .map_err(ApiError)?;
        Ok(msg)
    }

    /// Defer the initial response (shows a loading state to the user).
    pub async fn defer(&self) -> Result<()> {
        if self.response_state.has_responded() {
            return Err(Error::other("interaction already responded"));
        }
        self.inner
            .create_response(
                &self.ctx.http,
                CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new()),
            )
            .await
            .map_err(ApiError)?;
        self.response_state.mark_responded();
        Ok(())
    }

    /// Edit the original deferred/sent response.
    pub async fn edit_response(
        &self,
        content: impl Into<String>,
    ) -> Result<serenity::model::channel::Message> {
        let msg = self
            .inner
            .edit_response(
                &self.ctx.http,
                EditInteractionResponse::new().content(content.into()),
            )
            .await
            .map_err(ApiError)?;
        Ok(msg)
    }

    /// Whether the initial response has been sent.
    pub fn has_responded(&self) -> bool {
        self.response_state.has_responded()
    }
}

// ── Component interaction (buttons / selects) ─────────────────────────────────

/// A wrapper around a component interaction (button press, select menu choice).
pub struct ComponentInteractionData {
    pub(crate) inner: ComponentInteraction,
    pub(crate) ctx: serenity::client::Context,
    response_state: ResponseState,
}

impl ComponentInteractionData {
    /// The custom ID of the component that was interacted with.
    pub fn custom_id(&self) -> &str {
        &self.inner.data.custom_id
    }

    /// The user who triggered the interaction.
    pub fn user(&self) -> &User {
        &self.inner.user
    }

    /// The guild this interaction was triggered in, if any.
    pub fn guild_id(&self) -> Option<GuildId> {
        self.inner.guild_id
    }

    /// Send the initial acknowledgement response.
    pub async fn respond(&self, content: impl Into<String>) -> Result<()> {
        if self.response_state.has_responded() {
            return Err(Error::other(
                "interaction already responded — use followup()",
            ));
        }
        let response = CreateInteractionResponse::Message(
            CreateInteractionResponseMessage::new().content(content.into()),
        );
        self.inner
            .create_response(&self.ctx.http, response)
            .await
            .map_err(ApiError)?;
        self.response_state.mark_responded();
        Ok(())
    }

    /// Defer the component interaction (removes the loading spinner).
    pub async fn defer(&self) -> Result<()> {
        if self.response_state.has_responded() {
            return Err(Error::other("interaction already responded"));
        }
        self.inner
            .create_response(&self.ctx.http, CreateInteractionResponse::Acknowledge)
            .await
            .map_err(ApiError)?;
        self.response_state.mark_responded();
        Ok(())
    }
}

// ── Modal interaction ─────────────────────────────────────────────────────────

/// A wrapper around a modal submission interaction.
pub struct ModalInteractionData {
    pub(crate) inner: ModalInteraction,
    pub(crate) ctx: serenity::client::Context,
    response_state: ResponseState,
}

impl ModalInteractionData {
    /// The custom ID of the modal.
    pub fn custom_id(&self) -> &str {
        &self.inner.data.custom_id
    }

    /// The user who submitted the modal.
    pub fn user(&self) -> &User {
        &self.inner.user
    }

    /// Send the initial response to the modal submission.
    pub async fn respond(&self, content: impl Into<String>) -> Result<()> {
        if self.response_state.has_responded() {
            return Err(Error::other(
                "interaction already responded — use followup()",
            ));
        }
        let response = CreateInteractionResponse::Message(
            CreateInteractionResponseMessage::new().content(content.into()),
        );
        self.inner
            .create_response(&self.ctx.http, response)
            .await
            .map_err(ApiError)?;
        self.response_state.mark_responded();
        Ok(())
    }

    /// Acknowledge the modal submission without sending a visible message.
    pub async fn defer(&self) -> Result<()> {
        if self.response_state.has_responded() {
            return Err(Error::other("interaction already responded"));
        }
        self.inner
            .create_response(&self.ctx.http, CreateInteractionResponse::Acknowledge)
            .await
            .map_err(ApiError)?;
        self.response_state.mark_responded();
        Ok(())
    }
}
