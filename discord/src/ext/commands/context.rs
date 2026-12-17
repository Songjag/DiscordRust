//! Unified Context — one type for prefix, slash, button, select, modal, event.
//!
//! DESIGN.md nguyên tắc 1: "Một Context cho mọi thứ."

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serenity::builder::{
    CreateAttachment, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseFollowup,
    CreateInteractionResponseMessage, CreatePoll, CreatePollAnswer,
};
use serenity::gateway::ShardMessenger;
use serenity::model::application::CommandInteraction;
use serenity::model::channel::Message;
use serenity::model::id::ShardId;

use crate::client::BotState;
use crate::error::{ApiError, Error, Result};
use crate::interaction::ContextInteraction;
use crate::model::{ChannelId, Color, Embed, GuildId, User, UserId};
use crate::ui::runtime::{
    InteractiveView, ModalForm, ModalHandler, ModalRegistration, ViewControl, ViewHandle,
};

/// Helper: convert a serenity error into our Error type.
fn api_err(e: serenity::Error) -> Error {
    Error::Api(Arc::new(ApiError(e)))
}

/// What kind of outbound call a test context recorded.
#[cfg_attr(not(feature = "testing"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordedKind {
    Send,
    Reply,
    Ephemeral,
    ComponentsV2,
    EditResponse,
}

/// One outbound call recorded by a test context (see `discord::testing`).
#[cfg_attr(not(feature = "testing"), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct RecordedMessage {
    pub(crate) kind: RecordedKind,
    pub(crate) content: Option<String>,
    pub(crate) embed: Option<Embed>,
    pub(crate) ephemeral: bool,
}

/// Recording sink behind `discord::testing::MockContext`. Present only on
/// contexts built for tests; production contexts never carry one.
pub(crate) struct TestSink {
    pub(crate) author: User,
    pub(crate) guild_id: Option<GuildId>,
    pub(crate) channel_id: ChannelId,
    pub(crate) interaction: bool,
    pub(crate) recorded: std::sync::Mutex<Vec<RecordedMessage>>,
}

impl TestSink {
    pub(crate) fn record(&self, message: RecordedMessage) {
        self.recorded
            .lock()
            .expect("test sink mutex poisoned")
            .push(message);
    }
}

/// The single context type passed to every command, interaction, and event.
///
/// Mirrors `discord.py`'s unified `Context` / `Interaction` — the framework
/// merges both into one type so users never learn a second context.
///
/// ```no_run
/// use discord::prelude::*;
///
/// #[hybrid]
/// async fn ping(ctx: Context) -> Result<()> {
///     ctx.send(Embed::new().title("Pong!").color(Color::GREEN)).await?;
///     Ok(())
/// }
/// ```
#[derive(Clone)]
pub struct Context {
    pub(crate) state: Arc<BotState>,
    pub(crate) http: Arc<serenity::http::Http>,
    pub(crate) cache: Arc<serenity::cache::Cache>,
    shard: Option<(ShardId, ShardMessenger)>,
    pub(crate) message: Option<Message>,
    pub(crate) args: String,
    pub(crate) invoked_with: String,
    pub(crate) interaction: Option<ContextInteraction>,
    response_lock: Arc<tokio::sync::Mutex<ReplyState>>,
    view_control: Option<Arc<ViewControl>>,
    /// Whether the interaction already got its initial response (or a defer).
    /// Later sends become followups.
    pub(crate) responded: Arc<AtomicBool>,
    pub(crate) test_sink: Option<Arc<TestSink>>,
}

// ── Send content trait ───────────────────────────────────────────────────────

/// Trait for types that can be passed to `Context::send`.
pub trait IntoSend {
    /// Convert content into the representation used by the send helpers.
    fn into_send_value(self) -> SendValue;
}

/// Internal representation of sendable content.
#[derive(Debug)]
pub enum SendValue {
    /// Plain-text message content.
    Text(String),
    /// A rich embed built with the framework's embed builder.
    Embed(Embed),
}

impl IntoSend for &str {
    fn into_send_value(self) -> SendValue {
        SendValue::Text(self.to_string())
    }
}

impl IntoSend for String {
    fn into_send_value(self) -> SendValue {
        SendValue::Text(self)
    }
}

impl IntoSend for &String {
    fn into_send_value(self) -> SendValue {
        SendValue::Text(self.clone())
    }
}

impl IntoSend for Embed {
    fn into_send_value(self) -> SendValue {
        SendValue::Embed(self)
    }
}

impl IntoSend for Color {
    fn into_send_value(self) -> SendValue {
        SendValue::Text(format!("#{:06X}", self.0))
    }
}

/// Protected by the response lock and shared by every Context clone.
#[derive(Default)]
struct ReplyState {
    deferred_pending: bool,
}

impl ReplyState {
    fn edit_deferred_poll(&self, responded: bool, has_poll: bool) -> bool {
        responded && self.deferred_pending && has_poll
    }
}

#[derive(Default)]
struct ReplyOptions {
    ephemeral: bool,
    components: Option<Vec<serenity::builder::CreateActionRow>>,
    files: Vec<CreateAttachment>,
    poll: Option<CreatePoll<serenity::builder::create_poll::Ready>>,
}

fn validate_poll(question: &str, answers: &[String], duration: std::time::Duration) -> Result<()> {
    const HOUR: u64 = 60 * 60;
    const MAX_HOURS: u64 = 32 * 24;
    if question.trim().is_empty() {
        return Err(Error::other("poll question must not be empty"));
    }
    if question.chars().count() > 300 {
        return Err(Error::other("poll question must not exceed 300 characters"));
    }
    if !(2..=10).contains(&answers.len()) {
        return Err(Error::other("poll requires between 2 and 10 answers"));
    }
    if answers.iter().any(|answer| answer.trim().is_empty()) {
        return Err(Error::other("poll answers must not be empty"));
    }
    if answers.iter().any(|answer| answer.chars().count() > 55) {
        return Err(Error::other("poll answers must not exceed 55 characters"));
    }
    let seconds = duration.as_secs();
    if duration.subsec_nanos() != 0
        || !seconds.is_multiple_of(HOUR)
        || !(HOUR..=MAX_HOURS * HOUR).contains(&seconds)
    {
        return Err(Error::other(
            "poll duration must be a whole number of hours from 1 hour to 32 days",
        ));
    }
    Ok(())
}

fn validate_voter_limit(limit: u8) -> Result<()> {
    if !(1..=100).contains(&limit) {
        return Err(Error::other("poll voter page limit must be 1..=100"));
    }
    Ok(())
}

fn poll_builder(
    question: String,
    answers: Vec<String>,
    duration: std::time::Duration,
    multiple: bool,
) -> Result<CreatePoll<serenity::builder::create_poll::Ready>> {
    validate_poll(&question, &answers, duration)?;
    let poll_answers = answers
        .into_iter()
        .map(|text| CreatePollAnswer::new().text(text))
        .collect();
    let mut poll = CreatePoll::new()
        .question(question)
        .answers(poll_answers)
        .duration(duration);
    if multiple {
        poll = poll.allow_multiselect();
    }
    Ok(poll)
}

impl Context {
    pub(crate) fn new_prefix(
        message: Message,
        args: String,
        invoked_with: String,
        state: Arc<BotState>,
        http: Arc<serenity::http::Http>,
        cache: Arc<serenity::cache::Cache>,
    ) -> Self {
        Self {
            state,
            http,
            cache,
            shard: None,
            message: Some(message),
            args,
            invoked_with,
            interaction: None,
            response_lock: Arc::new(tokio::sync::Mutex::new(ReplyState::default())),
            view_control: None,
            responded: Arc::new(AtomicBool::new(false)),
            test_sink: None,
        }
    }

    pub(crate) fn new_slash(
        interaction: CommandInteraction,
        state: Arc<BotState>,
        serenity_ctx: serenity::client::Context,
    ) -> Self {
        Self {
            state,
            http: serenity_ctx.http,
            cache: serenity_ctx.cache,
            shard: Some((serenity_ctx.shard_id, serenity_ctx.shard)),
            message: None,
            args: String::new(),
            invoked_with: interaction.data.name.clone(),
            interaction: Some(ContextInteraction::Command(Arc::new(interaction))),
            response_lock: Arc::new(tokio::sync::Mutex::new(ReplyState::default())),
            view_control: None,
            responded: Arc::new(AtomicBool::new(false)),
            test_sink: None,
        }
    }

    pub(crate) fn new_component(
        interaction: serenity::model::application::ComponentInteraction,
        state: Arc<BotState>,
        serenity_ctx: serenity::client::Context,
        control: Arc<ViewControl>,
    ) -> Self {
        Self {
            state,
            http: serenity_ctx.http,
            cache: serenity_ctx.cache,
            shard: Some((serenity_ctx.shard_id, serenity_ctx.shard)),
            message: None,
            args: String::new(),
            invoked_with: interaction.data.custom_id.clone(),
            interaction: Some(ContextInteraction::Component(Arc::new(interaction))),
            response_lock: Arc::new(tokio::sync::Mutex::new(ReplyState::default())),
            view_control: Some(control),
            responded: Arc::new(AtomicBool::new(false)),
            test_sink: None,
        }
    }

    pub(crate) fn new_modal(
        interaction: serenity::model::application::ModalInteraction,
        state: Arc<BotState>,
        serenity_ctx: serenity::client::Context,
    ) -> Self {
        Self {
            state,
            http: serenity_ctx.http,
            cache: serenity_ctx.cache,
            shard: Some((serenity_ctx.shard_id, serenity_ctx.shard)),
            message: None,
            args: String::new(),
            invoked_with: interaction.data.custom_id.clone(),
            interaction: Some(ContextInteraction::Modal(Arc::new(interaction))),
            response_lock: Arc::new(tokio::sync::Mutex::new(ReplyState::default())),
            view_control: None,
            responded: Arc::new(AtomicBool::new(false)),
            test_sink: None,
        }
    }

    #[cfg_attr(not(feature = "testing"), allow(dead_code))]
    pub(crate) fn new_test(
        sink: Arc<TestSink>,
        args: String,
        invoked_with: String,
        state: Arc<BotState>,
        http: Arc<serenity::http::Http>,
        cache: Arc<serenity::cache::Cache>,
    ) -> Self {
        Self {
            state,
            http,
            cache,
            shard: None,
            message: None,
            args,
            invoked_with,
            interaction: None,
            response_lock: Arc::new(tokio::sync::Mutex::new(ReplyState::default())),
            view_control: None,
            responded: Arc::new(AtomicBool::new(false)),
            test_sink: Some(sink),
        }
    }

    pub(crate) fn with_shard(mut self, id: ShardId, shard: ShardMessenger) -> Self {
        self.shard = Some((id, shard));
        self
    }

    /// ID of the shard serving this context, or `None` without a gateway shard.
    pub fn shard_id(&self) -> Option<u32> {
        self.shard.as_ref().map(|(id, _)| id.0)
    }

    /// Latest heartbeat latency of this context's shard. Returns `None` when the
    /// context has no gateway shard or the local runner has no sample available.
    /// This never falls back to the average across shards.
    pub async fn latency(&self) -> Option<std::time::Duration> {
        self.state.shard_latency(self.shard_id()?).await
    }

    /// Re-sync every application command with Discord right now, without
    /// restarting the bot: replaces the global scope (or the guild-sync
    /// guild) plus every guild with explicit registrations, exactly like
    /// the sync performed on ready. Returns the `(scope, command count)`
    /// pairs written; a `None` scope is the global scope.
    ///
    /// This overwrites whatever Discord currently has, so stale commands
    /// disappear. Guard it behind your own owner/password check — anyone
    /// who can call it can rewrite the bot's command list.
    pub async fn sync_commands(&self) -> Result<Vec<(Option<GuildId>, usize)>> {
        let (tree, guild_sync) = self
            .state
            .command_sync
            .as_ref()
            .ok_or_else(|| Error::other("command sync is unavailable before the bot runs"))?;
        tree.sync_all(&self.state.http, *guild_sync).await
    }

    fn presence_shard(&self) -> Result<&ShardMessenger> {
        self.shard
            .as_ref()
            .map(|(_, messenger)| messenger)
            .ok_or_else(|| Error::other("presence requires a gateway shard"))
    }

    /// Request an activity update on this shard. Serenity does not acknowledge delivery.
    pub fn set_activity(&self, activity: crate::model::Activity) -> Result<()> {
        self.presence_shard()?
            .set_activity(Some(activity.into_gateway()));
        Ok(())
    }

    /// Clear this shard's activity while retaining its current status.
    pub fn clear_activity(&self) -> Result<()> {
        self.presence_shard()?.set_activity(None);
        Ok(())
    }

    /// Update this shard's online status while retaining its activity.
    pub fn set_status(&self, status: crate::model::Status) -> Result<()> {
        self.presence_shard()?.set_status(status.into_gateway());
        Ok(())
    }

    /// Update this shard's activity and status; return an error without a gateway shard.
    pub fn set_presence(
        &self,
        activity: Option<crate::model::Activity>,
        status: crate::model::Status,
    ) -> Result<()> {
        self.presence_shard()?.set_presence(
            activity.map(crate::model::Activity::into_gateway),
            status.into_gateway(),
        );
        Ok(())
    }

    pub(crate) fn command_interaction(&self) -> Option<&CommandInteraction> {
        match &self.interaction {
            Some(ContextInteraction::Command(interaction)) => Some(interaction),
            _ => None,
        }
    }

    /// The user targeted by a user context-menu command.
    pub fn target_user(&self) -> Option<&User> {
        match self.command_interaction()?.data.target()? {
            serenity::model::application::ResolvedTarget::User(user, _) => Some(user),
            _ => None,
        }
    }

    /// Message that invoked a prefix command, if any.
    pub fn message(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    /// The message targeted by a message context-menu command.
    pub fn target_message(&self) -> Option<&Message> {
        match self.command_interaction()?.data.target()? {
            serenity::model::application::ResolvedTarget::Message(message) => Some(message),
            _ => None,
        }
    }

    // ── Identity ───────────────────────────────────────────────────────────

    /// The user who invoked the command / interaction.
    pub fn author(&self) -> &User {
        if let Some(sink) = &self.test_sink {
            &sink.author
        } else if let Some(msg) = &self.message {
            &msg.author
        } else if let Some(inter) = &self.interaction {
            inter.user()
        } else {
            unreachable!("Context has neither message nor interaction")
        }
    }

    /// The user ID of the invoker.
    pub fn author_id(&self) -> UserId {
        self.author().id
    }

    /// The guild this was invoked in, if any.
    pub fn guild_id(&self) -> Option<GuildId> {
        if let Some(sink) = &self.test_sink {
            sink.guild_id
        } else if let Some(msg) = &self.message {
            msg.guild_id
        } else if let Some(inter) = &self.interaction {
            inter.guild_id()
        } else {
            None
        }
    }

    /// The channel the command was invoked in.
    pub fn channel_id(&self) -> ChannelId {
        if let Some(sink) = &self.test_sink {
            sink.channel_id
        } else if let Some(msg) = &self.message {
            msg.channel_id
        } else if let Some(inter) = &self.interaction {
            inter.channel_id()
        } else {
            unreachable!("Context has neither message nor interaction")
        }
    }

    /// True if this context originated from a slash / button / select / modal.
    pub fn is_interaction(&self) -> bool {
        self.interaction.is_some() || self.test_sink.as_ref().is_some_and(|sink| sink.interaction)
    }

    /// True if this context is in a guild (not DM).
    pub fn is_guild(&self) -> bool {
        self.guild_id().is_some()
    }

    /// The name the command was invoked with (may be an alias).
    pub fn invoked_with(&self) -> &str {
        &self.invoked_with
    }

    /// The command name (same as invoked_with for now).
    pub fn command_name(&self) -> &str {
        &self.invoked_with
    }

    /// The bot's name.
    pub fn bot_name(&self) -> &str {
        "discord.rs bot"
    }

    // ── Arguments ───────────────────────────────────────────────────────────

    /// Raw argument string (everything after the command name and prefix).
    pub fn args(&self) -> &str {
        &self.args
    }

    // ── Permissions ─────────────────────────────────────────────────────────

    /// Whether the author has `perm` in the current channel.
    ///
    /// Fails closed: returns `false` in DMs or when permissions cannot be
    /// resolved (e.g. guild not cached yet). Administrator implies everything.
    pub fn author_has_permission(&self, perm: crate::model::Permissions) -> bool {
        use crate::model::Permissions;
        let granted = if let Some(inter) = &self.interaction {
            // Discord sends the resolved channel permissions with the interaction.
            inter.member().and_then(|m| m.permissions)
        } else if let Some(msg) = &self.message {
            (|| {
                let guild_id = msg.guild_id?;
                let member = msg.member.as_ref()?;
                let guild = self.cache.guild(guild_id)?;
                let channel = guild.channels.get(&msg.channel_id)?;
                Some(guild.partial_member_permissions_in(channel, msg.author.id, member))
            })()
        } else {
            None
        };
        match granted {
            Some(p) => p.contains(Permissions::ADMINISTRATOR) || p.contains(perm),
            None => false,
        }
    }

    // ── Messaging ───────────────────────────────────────────────────────────

    /// Answer an interaction: initial response the first time, followup after
    /// that, except a poll completing a defer edits the original response.
    async fn interaction_reply(
        &self,
        inter: &ContextInteraction,
        content: Option<String>,
        embeds: Vec<CreateEmbed>,
        options: ReplyOptions,
    ) -> Result<Message> {
        let ReplyOptions {
            ephemeral,
            components,
            files,
            poll,
        } = options;
        let mut state = self.response_lock.lock().await;
        let http = &self.http;
        let responded = self.responded.load(Ordering::SeqCst);
        if let Some(poll) = poll
            .as_ref()
            .filter(|_| state.edit_deferred_poll(responded, true))
        {
            // Poll is only sent by send_poll: no text/embed/files accompany it.
            // Serenity 0.12.5's EditInteractionResponse lacks a poll setter.
            let message = inter.complete_deferred_poll(http, poll).await?;
            state.deferred_pending = false;
            return Ok(message);
        }
        if responded {
            let mut f = CreateInteractionResponseFollowup::new()
                .ephemeral(ephemeral)
                .add_files(files);
            if let Some(c) = content {
                f = f.content(c);
            }
            if !embeds.is_empty() {
                f = f.embeds(embeds.clone());
            }
            if let Some(components) = components {
                f = f.components(components);
            }
            if let Some(poll) = poll {
                f = f.poll(poll);
            }
            let message = inter.create_followup(http, f).await?;
            // The first ordinary followup after defer also completes the original.
            state.deferred_pending = false;
            Ok(message)
        } else {
            let mut m = CreateInteractionResponseMessage::new()
                .ephemeral(ephemeral)
                .add_files(files);
            if let Some(c) = content {
                m = m.content(c);
            }
            if !embeds.is_empty() {
                m = m.embeds(embeds);
            }
            if let Some(components) = components {
                m = m.components(components);
            }
            if let Some(poll) = poll {
                m = m.poll(poll);
            }
            inter
                .create_response(http, CreateInteractionResponse::Message(m))
                .await?;
            self.responded.store(true, Ordering::SeqCst);
            inter.get_response(http).await
        }
    }

    /// Record an outbound call on a test context and fabricate its message.
    pub(crate) fn record_test_message(
        &self,
        kind: RecordedKind,
        content: Option<String>,
        embed: Option<Embed>,
        ephemeral: bool,
    ) -> Option<Message> {
        let sink = self.test_sink.as_ref()?;
        let mut message = Message::default();
        message.channel_id = sink.channel_id;
        message.guild_id = sink.guild_id;
        message.author = sink.author.clone();
        message.content = content.clone().unwrap_or_default();
        sink.record(RecordedMessage {
            kind,
            content,
            embed,
            ephemeral,
        });
        self.responded.store(true, Ordering::SeqCst);
        Some(message)
    }

    /// Send a message to the channel. Accepts `&str`, `String`, `Embed`.
    ///
    /// Returns the created message (prefix) or the interaction response (slash).
    pub async fn send(&self, content: impl IntoSend) -> Result<Message> {
        if self.test_sink.is_some() {
            let (text, embed) = match content.into_send_value() {
                SendValue::Text(t) => (Some(t), None),
                SendValue::Embed(e) => (None, Some(e)),
            };
            return Ok(self
                .record_test_message(RecordedKind::Send, text, embed, false)
                .expect("test sink checked above"));
        }
        let (text, embed) = match content.into_send_value() {
            SendValue::Text(t) => (Some(t), None),
            SendValue::Embed(e) => (None, Some(e.to_serenity())),
        };
        if let Some(inter) = &self.interaction {
            return self
                .interaction_reply(
                    inter,
                    text,
                    embed.into_iter().collect(),
                    ReplyOptions::default(),
                )
                .await;
        }
        let Some(msg) = &self.message else {
            return Err(Error::other("no channel to send to"));
        };
        use serenity::builder::CreateMessage;
        let mut m = CreateMessage::new();
        if let Some(t) = text {
            m = m.content(t);
        }
        if let Some(e) = embed {
            m = m.embed(e);
        }
        msg.channel_id
            .send_message(&self.http, m)
            .await
            .map_err(api_err)
    }

    /// Upload a local file using its basename, checking [`Self::attachment_size_limit`]
    /// before reading its contents. Serenity's transport buffers accepted files.
    pub async fn send_file(&self, path: impl AsRef<std::path::Path>) -> Result<Message> {
        self.send_with_files("", [path]).await
    }

    /// Per-file byte limit used by local upload checks. Interaction payloads take
    /// priority; otherwise cached guild boost tiers use 50/100 MiB, with 20 MiB as
    /// the default. Cache misses/experimental upload perks may yield a lower limit.
    /// This is not an aggregate request-size or multipart-overhead guarantee.
    pub fn attachment_size_limit(&self) -> u64 {
        let tier = self
            .guild_id()
            .and_then(|id| self.cache.guild(id))
            .map(|guild| guild.premium_tier);
        super::uploads::upload_limit(
            self.interaction
                .as_ref()
                .map(ContextInteraction::attachment_size_limit),
            tier,
        )
    }

    /// Check each local file's size before buffering it and sending a channel
    /// message or interaction response. Only regular files are accepted; reads are
    /// bounded if a file grows during upload preparation. All files must pass
    /// before any message request. Discord still enforces aggregate request limits.
    pub async fn send_with_files(
        &self,
        content: impl Into<String>,
        paths: impl IntoIterator<Item = impl AsRef<std::path::Path>>,
    ) -> Result<Message> {
        let mut files = Vec::new();
        let limit = self.attachment_size_limit();
        for path in paths {
            let path = path.as_ref();
            files.push(
                super::uploads::read_attachment(path, limit)
                    .await
                    .map_err(|error| {
                        Error::other(format!(
                            "cannot read attachment {}: {error}",
                            path.display()
                        ))
                    })?,
            );
        }
        let content = content.into();
        let content = (!content.is_empty()).then_some(content);
        if let Some(inter) = &self.interaction {
            return self
                .interaction_reply(
                    inter,
                    content,
                    Vec::new(),
                    ReplyOptions {
                        files,
                        ..Default::default()
                    },
                )
                .await;
        }
        let message = self
            .message
            .as_ref()
            .ok_or_else(|| Error::other("no channel to send to"))?;
        let mut builder = serenity::builder::CreateMessage::new().add_files(files);
        if let Some(content) = content {
            builder = builder.content(content);
        }
        message
            .channel_id
            .send_message(&self.http, builder)
            .await
            .map_err(api_err)
    }

    /// Add a Unicode or custom emoji reaction to the invoking prefix message.
    pub async fn react<E>(&self, emoji: E) -> Result<()>
    where
        E: TryInto<crate::model::ReactionType>,
        E::Error: std::fmt::Display,
    {
        let message = self
            .message
            .as_ref()
            .ok_or_else(|| Error::other("react requires an invoking prefix message"))?;
        let emoji = emoji
            .try_into()
            .map_err(|error| Error::other(format!("invalid reaction: {error}")))?;
        message
            .react(&self.http, emoji)
            .await
            .map(|_| ())
            .map_err(api_err)
    }

    /// Create a poll in the current channel or interaction response.
    pub async fn send_poll(
        &self,
        question: impl Into<String>,
        answers: impl IntoIterator<Item = impl Into<String>>,
        duration: std::time::Duration,
        multiple: bool,
    ) -> Result<Message> {
        let question = question.into();
        let answers: Vec<String> = answers.into_iter().map(Into::into).collect();
        let poll = poll_builder(question, answers, duration, multiple)?;
        if let Some(inter) = &self.interaction {
            return self
                .interaction_reply(
                    inter,
                    None,
                    Vec::new(),
                    ReplyOptions {
                        poll: Some(poll),
                        ..Default::default()
                    },
                )
                .await;
        }
        let message = self
            .message
            .as_ref()
            .ok_or_else(|| Error::other("no channel to send to"))?;
        message
            .channel_id
            .send_message(
                &self.http,
                serenity::builder::CreateMessage::new().poll(poll),
            )
            .await
            .map_err(api_err)
    }

    /// End a poll owned by the current bot.
    pub async fn end_poll(&self, message_id: crate::model::MessageId) -> Result<Message> {
        self.channel_id()
            .end_poll(&self.http, message_id)
            .await
            .map_err(api_err)
    }

    /// Fetch a poll's current counts from a message in this channel.
    /// Can read any author's poll the bot can access; see [`Self::poll_results_in`].
    pub async fn poll_results(
        &self,
        message_id: crate::model::MessageId,
    ) -> Result<crate::model::PollSnapshot> {
        self.poll_results_in(self.channel_id(), message_id).await
    }

    /// Fetch counts in a specified readable channel. The bot needs VIEW_CHANNEL
    /// and READ_MESSAGE_HISTORY, plus MESSAGE_CONTENT access to receive poll data.
    /// Missing results remain unknown; only `is_finalized == Some(true)` marks an
    /// accurate final tally. Authorize the invoker before disclosing other channels.
    pub async fn poll_results_in(
        &self,
        channel: ChannelId,
        message_id: crate::model::MessageId,
    ) -> Result<crate::model::PollSnapshot> {
        let message = self
            .http
            .get_message(channel, message_id)
            .await
            .map_err(|error| {
                moderation_error(
                    error,
                    "VIEW_CHANNEL and READ_MESSAGE_HISTORY for poll results",
                )
            })?;
        crate::model::PollSnapshot::from_message(&message)
    }

    /// List a page of voters for one answer in the current channel (1..=100).
    /// Use an answer ID from the poll, and paginate with the last user ID.
    pub async fn poll_voters(
        &self,
        message_id: crate::model::MessageId,
        answer_id: crate::model::AnswerId,
        limit: u8,
        after: Option<UserId>,
    ) -> Result<Vec<User>> {
        self.poll_voters_in(self.channel_id(), message_id, answer_id, limit, after)
            .await
    }

    /// List one answer's voters in an accessible channel. Discord decides access;
    /// a forbidden response is a permission error, never an empty fabricated page.
    /// Limit is 1..=100; `after` is a user ID cursor. Check the invoker separately.
    pub async fn poll_voters_in(
        &self,
        channel: ChannelId,
        message_id: crate::model::MessageId,
        answer_id: crate::model::AnswerId,
        limit: u8,
        after: Option<UserId>,
    ) -> Result<Vec<User>> {
        validate_voter_limit(limit)?;
        self.http
            .get_poll_answer_voters(channel, message_id, answer_id, after, Some(limit))
            .await
            .map_err(|error| {
                moderation_error(
                    error,
                    "VIEW_CHANNEL and READ_MESSAGE_HISTORY for poll voters",
                )
            })
    }

    /// Send an ephemeral message (only visible to the invoker).
    /// Through a prefix command this falls back to a normal `send`.
    pub async fn send_ephemeral(&self, content: impl Into<String>) -> Result<Message> {
        if self.test_sink.is_some() {
            return Ok(self
                .record_test_message(RecordedKind::Ephemeral, Some(content.into()), None, true)
                .expect("test sink checked above"));
        }
        if let Some(inter) = &self.interaction {
            self.interaction_reply(
                inter,
                Some(content.into()),
                Vec::new(),
                ReplyOptions {
                    ephemeral: true,
                    ..Default::default()
                },
            )
            .await
        } else {
            self.send(content.into()).await
        }
    }

    /// Reply to the invoking message (prefix) / interaction response (slash).
    pub async fn reply(&self, content: impl Into<String>) -> Result<Message> {
        if self.test_sink.is_some() {
            return Ok(self
                .record_test_message(RecordedKind::Reply, Some(content.into()), None, false)
                .expect("test sink checked above"));
        }
        if let Some(msg) = &self.message {
            use serenity::builder::{CreateAllowedMentions, CreateMessage};
            msg.channel_id
                .send_message(
                    &self.http,
                    CreateMessage::new()
                        .content(content.into())
                        .reference_message(msg)
                        .allowed_mentions(CreateAllowedMentions::new().replied_user(true)),
                )
                .await
                .map_err(api_err)
        } else {
            self.send(content.into()).await
        }
    }

    /// Respond in a view handler (ephemeral to the person who interacted).
    pub async fn respond(&self, content: impl Into<String>) -> Result<()> {
        self.send_ephemeral(content).await.map(|_| ())
    }

    /// Start building a unified response, discord.py style:
    /// `ctx.response().content("hi").embed(e).view(v).send().await`.
    ///
    /// See [`ResponseBuilder`] for routing and the Components V2
    /// exclusivity rule. Existing `send`/`respond`/`send_view`/
    /// `send_components_v2`/`respond_components_v2` are unchanged.
    pub fn response(&self) -> ResponseBuilder {
        ResponseBuilder {
            ctx: self.clone(),
            content: None,
            embeds: Vec::new(),
            view: None,
            ephemeral: false,
            files: Vec::new(),
        }
    }

    /// Answer with a Components V2 layout as the interaction response itself.
    ///
    /// Three paths, chosen by context state:
    ///
    /// - Interaction not yet acknowledged: the layout is sent as the
    ///   initial interaction response. Discord requires this within
    ///   3 seconds of the interaction arriving.
    /// - Interaction already acknowledged or deferred (for example after
    ///   [`Context::defer`] or [`Context::respond`]): the original
    ///   response is edited into the layout, clearing legacy
    ///   content/embeds.
    /// - Prefix context: falls back to [`Context::send_components_v2`],
    ///   posting the layout as a normal channel message.
    ///
    /// Unlike the ephemeral-ack plus channel-message workaround, the user
    /// sees exactly one message. Note the layout is public; Components V2
    /// responses cannot be made ephemeral after a public acknowledgement.
    pub async fn respond_components_v2(&self, layout: crate::ui::ComponentsV2) -> Result<()> {
        self.respond_components_v2_inner(layout, false).await
    }

    pub(crate) async fn respond_components_v2_inner(
        &self,
        layout: crate::ui::ComponentsV2,
        ephemeral: bool,
    ) -> Result<()> {
        use crate::ui::components_v2::{interaction_edit_payload, interaction_response_payload};
        if self.test_sink.is_some() {
            layout.into_parts()?;
            self.record_test_message(RecordedKind::ComponentsV2, None, None, false);
            return Ok(());
        }
        let Some(interaction) = &self.interaction else {
            self.send_components_v2(layout).await?;
            return Ok(());
        };
        let (payload, files) = layout.into_parts()?;
        let mut state = self.response_lock.lock().await;
        if self.responded.load(Ordering::SeqCst) {
            if ephemeral {
                return Err(Error::other(
                    "ephemeral Components V2 must be the initial interaction response",
                ));
            }
            self.http
                .edit_original_interaction_response(
                    interaction.token(),
                    &interaction_edit_payload(payload),
                    files,
                )
                .await
                .map_err(api_err)?;
            state.deferred_pending = false;
        } else {
            self.http
                .create_interaction_response(
                    interaction.id(),
                    interaction.token(),
                    &interaction_response_payload(payload, ephemeral),
                    files,
                )
                .await
                .map_err(api_err)?;
            self.responded.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Edit the original interaction response with new content or an embed.
    ///
    /// If the interaction has not been acknowledged yet, this sends the
    /// content as the initial response instead (within Discord's
    /// 3-second acknowledgement window). After [`Context::defer`] it
    /// completes the deferred response. Prefix contexts have no
    /// interaction response to edit and return an error; use
    /// [`Context::send`] there.
    pub async fn edit_response(&self, content: impl IntoSend) -> Result<Message> {
        if self.test_sink.is_some() {
            let (text, embed) = match content.into_send_value() {
                SendValue::Text(t) => (Some(t), None),
                SendValue::Embed(e) => (None, Some(e)),
            };
            return Ok(self
                .record_test_message(RecordedKind::EditResponse, text, embed, false)
                .expect("test sink checked above"));
        }
        let Some(interaction) = &self.interaction else {
            return Err(Error::other(
                "edit_response requires an interaction context",
            ));
        };
        let (text, embed) = match content.into_send_value() {
            SendValue::Text(t) => (Some(t), None),
            SendValue::Embed(e) => (None, Some(e.to_serenity())),
        };
        let mut state = self.response_lock.lock().await;
        if !self.responded.load(Ordering::SeqCst) {
            let mut message = CreateInteractionResponseMessage::new();
            if let Some(text) = text {
                message = message.content(text);
            }
            if let Some(embed) = embed {
                message = message.embed(embed);
            }
            interaction
                .create_response(&self.http, CreateInteractionResponse::Message(message))
                .await?;
            self.responded.store(true, Ordering::SeqCst);
            return interaction.get_response(&self.http).await;
        }
        let mut edit = serenity::builder::EditInteractionResponse::new();
        if let Some(text) = text {
            edit = edit.content(text);
        }
        if let Some(embed) = embed {
            edit = edit.embed(embed);
        }
        let message = self
            .http
            .edit_original_interaction_response(interaction.token(), &edit, Vec::new())
            .await
            .map_err(api_err)?;
        state.deferred_pending = false;
        Ok(message)
    }

    /// Send text pages with buttons and normal view timeout/store cleanup.
    pub async fn send_paginator(
        &self,
        paginator: crate::ui::Paginator,
    ) -> Result<ViewHandle<crate::ui::Paginator>> {
        let content = paginator.current_page().to_owned();
        self.send_view(content, paginator).await
    }

    /// Send a message with an owned view, registering handlers and timeout cleanup.
    pub async fn send_view<V: InteractiveView>(
        &self,
        text: impl Into<String>,
        view: V,
    ) -> Result<ViewHandle<V>> {
        let text = text.into();
        let components = view.components();
        let message = if let Some(interaction) = &self.interaction {
            self.interaction_reply(
                interaction,
                Some(text),
                Vec::new(),
                ReplyOptions {
                    components: Some(components),
                    ..Default::default()
                },
            )
            .await?
        } else {
            self.channel_id()
                .send_message(
                    &self.http,
                    serenity::builder::CreateMessage::new()
                        .content(text)
                        .components(components),
                )
                .await
                .map_err(api_err)?
        };
        Ok(self.state.ui.register(message, view, self.clone()).await)
    }

    /// Open a form and dispatch its eventual submission in a separate task.
    /// Only command and component interactions can open modals, before responding.
    pub async fn open_modal<M: ModalForm + ModalHandler>(&self) -> Result<()> {
        let Some(interaction) = &self.interaction else {
            return Err(Error::other(
                "modals require a slash command or component interaction",
            ));
        };
        if matches!(interaction, ContextInteraction::Modal(_)) {
            return Err(Error::other("a modal submission cannot open another modal"));
        }
        let _guard = self.response_lock.lock().await;
        if self.responded.load(Ordering::SeqCst) {
            return Err(Error::other(
                "interaction already responded; cannot open a modal",
            ));
        }
        // Interaction IDs are globally unique, including across process restarts.
        let id = match interaction {
            ContextInteraction::Command(i) => i.id,
            ContextInteraction::Component(i) => i.id,
            ContextInteraction::Modal(_) => unreachable!(),
        };
        let custom_id = format!("modal:{id}");
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.state.ui.modals.write().await.insert(
            custom_id.clone(),
            ModalRegistration {
                user_id: self.author_id(),
                sender,
            },
        );
        if let Err(error) = interaction
            .create_response(
                &self.http,
                CreateInteractionResponse::Modal(M::build(&custom_id)),
            )
            .await
        {
            self.state.ui.modals.write().await.remove(&custom_id);
            return Err(error);
        }
        self.responded.store(true, Ordering::SeqCst);
        let state = self.state.clone();
        tokio::spawn(async move {
            let submission =
                tokio::time::timeout(std::time::Duration::from_secs(900), receiver).await;
            state.ui.modals.write().await.remove(&custom_id);
            let Ok(Ok(submission)) = submission else {
                return;
            };
            let context =
                Context::new_modal(submission.interaction, state, submission.serenity_ctx);
            let result = match M::from_inputs(&submission.inputs) {
                Ok(form) => form.on_submit(context.clone()).await,
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                tracing::warn!(%error, "modal submission failed");
                let _ = context.respond(error.to_string()).await;
            } else if !context.responded.load(Ordering::SeqCst) {
                let _ = context.respond("Submitted.").await;
            }
        });
        Ok(())
    }

    /// Defer the response (shows "Bot is thinking..." for slash).
    /// The first poll after defer edits the original response; later sends are followups.
    /// No-op for prefix commands except broadcasting typing.
    pub async fn defer(&self) -> Result<()> {
        if let Some(inter) = &self.interaction {
            let mut state = self.response_lock.lock().await;
            if self.responded.load(Ordering::SeqCst) {
                return Ok(());
            }
            if let Err(e) = inter
                .create_response(
                    &self.http,
                    CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new()),
                )
                .await
            {
                self.responded.store(false, Ordering::SeqCst);
                return Err(e);
            }
            state.deferred_pending = true;
            self.responded.store(true, Ordering::SeqCst);
        } else if let Some(msg) = &self.message {
            // Prefix: show "Bot is typing..." instead.
            let _ = msg.channel_id.broadcast_typing(&self.http).await;
        }
        Ok(())
    }

    /// Acknowledge a component (or a modal attached to a message) without changes.
    pub async fn defer_update(&self) -> Result<()> {
        let _guard = self.response_lock.lock().await;
        if self.responded.load(Ordering::SeqCst) {
            return Ok(());
        }
        let interaction = match &self.interaction {
            Some(interaction @ ContextInteraction::Component(_)) => interaction,
            Some(interaction @ ContextInteraction::Modal(modal)) if modal.message.is_some() => {
                interaction
            }
            _ => {
                return Err(Error::other(
                    "defer_update requires a message component interaction",
                ))
            }
        };
        interaction
            .create_response(&self.http, CreateInteractionResponse::Acknowledge)
            .await?;
        self.responded.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Stop the current view and release all waiters.
    pub fn stop_view(&self) {
        if let Some(control) = &self.view_control {
            control.stop();
        }
    }

    /// Edit the source message and redraw this view's components.
    pub async fn edit<V: InteractiveView + ?Sized>(
        &self,
        content: impl Into<String>,
        view: &V,
    ) -> Result<()> {
        let content = content.into();
        let components = view.components();
        let _guard = self.response_lock.lock().await;
        let source = match &self.interaction {
            Some(ContextInteraction::Component(component)) => Some(&*component.message),
            Some(ContextInteraction::Modal(modal)) => modal.message.as_deref(),
            _ => None,
        };
        if let Some(source) = source {
            let interaction = self
                .interaction
                .as_ref()
                .expect("source requires interaction");
            if !self.responded.load(Ordering::SeqCst) {
                interaction
                    .create_response(
                        &self.http,
                        CreateInteractionResponse::UpdateMessage(
                            CreateInteractionResponseMessage::new()
                                .content(content)
                                .components(components),
                        ),
                    )
                    .await?;
                self.responded.store(true, Ordering::SeqCst);
            } else {
                // A prior ephemeral response must not redirect edits away from the view.
                source
                    .channel_id
                    .edit_message(
                        &self.http,
                        source.id,
                        serenity::builder::EditMessage::new()
                            .content(content)
                            .components(components),
                    )
                    .await
                    .map_err(api_err)?;
            }
            return Ok(());
        }
        Err(Error::other(
            "edit requires a component interaction with a source message",
        ))
    }

    /// The invoker's current guild voice channel, when cached.
    pub async fn author_voice_channel(&self) -> Option<ChannelId> {
        let guild = self.cache.guild(self.guild_id()?)?;
        guild.voice_states.get(&self.author_id())?.channel_id
    }

    /// Join the invoker's voice channel. Voice must be enabled on the bot.
    pub async fn join_voice(&self) -> Result<crate::voice::VoiceCall> {
        let guild_id = self
            .guild_id()
            .ok_or_else(|| Error::other("voice requires a guild"))?;
        let manager = self
            .state
            .voice
            .clone()
            .ok_or_else(|| Error::other("voice is not enabled"))?;
        let channel_id = self
            .author_voice_channel()
            .await
            .ok_or_else(|| Error::other("join a voice channel first"))?;
        manager
            .join(guild_id, channel_id)
            .await
            .map_err(|error| Error::other(format!("{error:?}")))?;
        Ok(crate::voice::VoiceCall::new(guild_id, manager))
    }

    /// Access this guild's voice controls without joining or moving channels.
    /// Voice must be enabled. An absent call has an empty queue; enqueue/play
    /// return an error until the bot has joined.
    pub fn voice_call(&self) -> Result<crate::voice::VoiceCall> {
        let guild_id = self
            .guild_id()
            .ok_or_else(|| Error::other("voice requires a guild"))?;
        let manager = self
            .state
            .voice
            .clone()
            .ok_or_else(|| Error::other("voice is not enabled"))?;
        Ok(crate::voice::VoiceCall::new(guild_id, manager))
    }

    /// Disconnect the bot from this guild's voice channel.
    pub async fn leave_voice(&self) -> Result<()> {
        self.voice_call()?.leave().await
    }

    // ── Guild moderation ────────────────────────────────────────────────────

    /// Create a guild event. Authorize the invoker separately from the bot.
    pub async fn create_scheduled_event(
        &self,
        name: &str,
        start_time: crate::model::Timestamp,
        kind: crate::model::ScheduledEventKind,
        description: Option<&str>,
    ) -> Result<crate::model::ScheduledEvent> {
        let guild = self
            .guild_id()
            .ok_or_else(|| Error::other("scheduled events require a guild context"))?;
        let builder = crate::model::scheduled_event::event_builder(
            name,
            start_time,
            kind,
            description,
            crate::model::Timestamp::now(),
        )?;
        self.http
            .create_scheduled_event(guild, &builder, None)
            .await
            .map_err(|e| moderation_error(e, "CREATE_EVENTS for scheduled event creation"))
    }

    /// List scheduled events visible to the bot in the invocation's guild.
    pub async fn list_scheduled_events(&self) -> Result<Vec<crate::model::ScheduledEvent>> {
        let guild = self
            .guild_id()
            .ok_or_else(|| Error::other("scheduled events require a guild context"))?;
        self.http
            .get_scheduled_events(guild, false)
            .await
            .map_err(|e| moderation_error(e, "VIEW_CHANNEL for scheduled events"))
    }

    /// Edit a future voice/external event in the current guild.
    ///
    /// Uses creation's name, description, venue and future-start validation.
    /// `None` leaves the description unchanged. Discord enforces status changes
    /// and ownership/permissions; authorize the invoker separately. A bot needs
    /// CREATE_EVENTS for its own events or MANAGE_EVENTS for others' events.
    pub async fn edit_scheduled_event(
        &self,
        id: crate::model::ScheduledEventId,
        name: &str,
        start_time: crate::model::Timestamp,
        kind: crate::model::ScheduledEventKind,
        description: Option<&str>,
    ) -> Result<crate::model::ScheduledEvent> {
        let guild = self
            .guild_id()
            .ok_or_else(|| Error::other("scheduled events require a guild context"))?;
        let builder = crate::model::scheduled_event::event_edit_builder(
            name,
            start_time,
            kind,
            description,
            crate::model::Timestamp::now(),
        )?;
        self.http
            .edit_scheduled_event(guild, id, &builder, None)
            .await
            .map_err(|e| {
                moderation_error(
                    e,
                    "CREATE_EVENTS or MANAGE_EVENTS for scheduled event editing",
                )
            })
    }

    /// List one page of interested users for a guild event, with member data when available.
    ///
    /// `limit` must be 1–100. Pass the last returned user's ID as `after` for the
    /// next page. Discord controls visibility; this cannot subscribe users.
    pub async fn scheduled_event_subscribers(
        &self,
        id: crate::model::ScheduledEventId,
        limit: u8,
        after: Option<UserId>,
    ) -> Result<Vec<crate::model::ScheduledEventUser>> {
        if !(1..=100).contains(&limit) {
            return Err(Error::other(
                "scheduled event subscriber limit must be from 1 to 100",
            ));
        }
        let guild = self
            .guild_id()
            .ok_or_else(|| Error::other("scheduled events require a guild context"))?;
        self.http
            .get_scheduled_event_users(
                guild,
                id,
                Some(u64::from(limit)),
                after.map(serenity::http::UserPagination::After),
                Some(true),
            )
            .await
            .map_err(|e| moderation_error(e, "VIEW_CHANNEL for scheduled event subscribers"))
    }

    /// Read Discord's interested-user count, retaining `None` when it is omitted.
    ///
    /// This is a snapshot, not a local count of a paged subscriber list.
    pub async fn scheduled_event_subscriber_count(
        &self,
        id: crate::model::ScheduledEventId,
    ) -> Result<Option<u64>> {
        let guild = self
            .guild_id()
            .ok_or_else(|| Error::other("scheduled events require a guild context"))?;
        Ok(self
            .http
            .get_scheduled_event(guild, id, true)
            .await
            .map_err(|e| moderation_error(e, "VIEW_CHANNEL for scheduled event subscriber count"))?
            .user_count)
    }

    /// Delete a guild event. Authorize the invoker separately.
    pub async fn delete_scheduled_event(&self, id: crate::model::ScheduledEventId) -> Result<()> {
        let guild = self
            .guild_id()
            .ok_or_else(|| Error::other("scheduled events require a guild context"))?;
        self.http
            .delete_scheduled_event(guild, id)
            .await
            .map_err(|e| moderation_error(e, "MANAGE_EVENTS for scheduled event deletion"))
    }

    fn moderation_guild(&self) -> Result<GuildId> {
        self.guild_id()
            .ok_or_else(|| Error::other("moderation helpers require a guild context"))
    }

    /// Timeout a guild member for a positive duration, at most 28 days.
    /// Requires the bot's MODERATE_MEMBERS permission and a lower-role target.
    /// This does not authorize the invoker; commands must check their caller.
    pub async fn timeout_member(
        &self,
        user_id: UserId,
        duration: std::time::Duration,
    ) -> Result<()> {
        let guild = self.moderation_guild()?;
        let until = timeout_until(duration, unix_millis()?)?;
        let builder =
            serenity::builder::EditMember::new().disable_communication_until_datetime(until);
        self.http
            .edit_member(guild, user_id, &builder, None)
            .await
            .map(|_| ())
            .map_err(|e| {
                moderation_error(
                    e,
                    "MODERATE_MEMBERS; check target role hierarchy and timeout restrictions",
                )
            })
    }

    /// Remove a member's timeout. Requires MODERATE_MEMBERS; check the invoker too.
    pub async fn remove_timeout(&self, user_id: UserId) -> Result<()> {
        let guild = self.moderation_guild()?;
        let builder = serenity::builder::EditMember::new().enable_communication();
        self.http
            .edit_member(guild, user_id, &builder, None)
            .await
            .map(|_| ())
            .map_err(|e| {
                moderation_error(
                    e,
                    "MODERATE_MEMBERS; check target role hierarchy and timeout restrictions",
                )
            })
    }

    /// Delete up to `limit` latest messages in the current guild channel.
    /// Uses 2..=100-message bulk requests only for sufficiently recent messages;
    /// old messages and singletons use individual deletes. Requires VIEW_CHANNEL,
    /// READ_MESSAGE_HISTORY and MANAGE_MESSAGES. Check the invoker separately.
    /// Count advances only after a successful request; bulk count is accepted IDs,
    /// not a per-message receipt. Stops on the first error; earlier successful
    /// deletes are not rolled back and an error does not carry a partial count.
    pub async fn purge(&self, limit: usize) -> Result<usize> {
        self.purge_inner(limit, None).await
    }

    /// Inspect at most `limit` latest messages and delete those matching all conditions.
    /// Nonmatches count toward the scan limit. Uses the same bulk-100 and old/single
    /// deletion path as [`Self::purge`], including its permissions and partial effects.
    /// Authorize the invoker separately; content filters need message-content access.
    pub async fn purge_filtered(&self, limit: usize, filter: &super::PurgeFilter) -> Result<usize> {
        filter.validate()?;
        self.purge_inner(limit, Some(filter)).await
    }

    async fn purge_inner(
        &self,
        limit: usize,
        filter: Option<&super::PurgeFilter>,
    ) -> Result<usize> {
        self.moderation_guild()?;
        let channel = self.channel_id();
        let http = &self.http;
        let mut deleted = 0;
        let mut inspected = 0;
        let mut before = None;
        let mut seen = std::collections::HashSet::new();
        while if filter.is_some() { inspected } else { deleted } < limit {
            let remaining = limit - if filter.is_some() { inspected } else { deleted };
            let page_limit = remaining.min(100) as u8;
            let messages = http
                .get_messages(
                    channel,
                    before.map(serenity::http::MessagePagination::Before),
                    Some(page_limit),
                )
                .await
                .map_err(|e| {
                    moderation_error(e, "VIEW_CHANNEL and READ_MESSAGE_HISTORY for purge")
                })?;
            if messages.is_empty() {
                break;
            }
            let next = messages.iter().map(|m| m.id).min();
            if before.is_some_and(|cursor| next >= Some(cursor)) {
                return Err(Error::other("purge message pagination did not advance"));
            }
            let ids: Vec<_> = messages
                .iter()
                .take(page_limit as usize)
                .filter(|message| filter.is_none_or(|filter| filter.matches(message)))
                .map(|m| m.id)
                .filter(|id| seen.insert(*id))
                .collect();
            inspected += messages.len().min(page_limit as usize);
            let batches = purge_batches(&ids, unix_millis()?);
            deleted += delete_batches(batches, |batch| async move {
                match batch {
                    PurgeBatch::Single(id) => http.delete_message(channel, id, None).await,
                    PurgeBatch::Bulk(ids) => {
                        http.delete_messages(
                            channel,
                            &serenity::json::json!({ "messages": ids }),
                            None,
                        )
                        .await
                    }
                }
                .map_err(|e| moderation_error(e, "MANAGE_MESSAGES for purge"))
            })
            .await?;
            before = next;
            if messages.len() < page_limit as usize {
                break;
            }
        }
        Ok(deleted)
    }

    /// Create a public thread from the current guild channel, not from a message.
    /// Requires CREATE_PUBLIC_THREADS (plus VIEW_CHANNEL and SEND_MESSAGES_IN_THREADS
    /// to use the thread). Discord rejects unsupported parents such as forums.
    /// Commands must authorize their invoker separately.
    pub async fn create_thread(
        &self,
        name: impl Into<String>,
    ) -> Result<crate::model::GuildChannel> {
        self.moderation_guild()?;
        let builder = public_thread(name.into())?;
        self.http
            .create_thread(self.channel_id(), &builder, None)
            .await
            .map_err(|e| {
                moderation_error(
                    e,
                    "CREATE_PUBLIC_THREADS; check parent channel type and permissions",
                )
            })
    }

    /// Create a private thread in the current guild text channel.
    /// Requires CREATE_PRIVATE_THREADS; Discord checks the parent and membership.
    /// `invitable` allows members without MANAGE_THREADS to invite others.
    /// Commands must authorize the invoker separately.
    pub async fn create_private_thread(
        &self,
        name: impl Into<String>,
        invitable: bool,
    ) -> Result<crate::model::GuildChannel> {
        self.moderation_guild()?;
        let builder = private_thread(name.into(), invitable)?;
        self.http
            .create_thread(self.channel_id(), &builder, None)
            .await
            .map_err(|e| {
                moderation_error(
                    e,
                    "CREATE_PRIVATE_THREADS; check parent channel type and permissions",
                )
            })
    }

    // ── Framework access ─────────────────────────────────────────────────────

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

fn unix_millis() -> Result<u64> {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::other("system clock is before UNIX epoch"))?
        .as_millis();
    u64::try_from(millis).map_err(|_| Error::other("system clock is outside supported range"))
}

fn timeout_until(duration: std::time::Duration, now_ms: u64) -> Result<crate::model::Timestamp> {
    const MAX: std::time::Duration = std::time::Duration::from_secs(28 * 24 * 60 * 60);
    if duration.is_zero() || duration > MAX {
        return Err(Error::other(
            "timeout duration must be positive and at most 28 days; use remove_timeout to clear it",
        ));
    }
    // Round sub-millisecond durations up; never silently turn a positive timeout into zero.
    let millis = duration.as_nanos().div_ceil(1_000_000);
    let until = now_ms
        .checked_add(millis as u64)
        .and_then(|t| i64::try_from(t).ok())
        .ok_or_else(|| Error::other("timeout timestamp is outside supported range"))?;
    crate::model::Timestamp::from_millis(until)
        .map_err(|_| Error::other("timeout timestamp is outside supported range"))
}

fn moderation_status_error(status: Option<u16>, permission: &str, upstream: Error) -> Error {
    if status == Some(403) {
        crate::error::CheckError::BotMissingPermission {
            permission: format!("{permission} (Discord returned HTTP 403)"),
        }
        .into()
    } else {
        upstream
    }
}

fn moderation_error(error: serenity::Error, permission: &str) -> Error {
    let status = match &error {
        serenity::Error::Http(http) => http.status_code().map(|s| s.as_u16()),
        _ => None,
    };
    moderation_status_error(status, permission, api_err(error))
}

#[derive(Debug, PartialEq, Eq)]
enum PurgeBatch {
    Single(crate::model::MessageId),
    Bulk(Vec<crate::model::MessageId>),
}

/// Discord refuses bulk deletion at 14 days. A one-minute margin avoids
/// classifying near-boundary messages as recent while requests are in flight.
fn purge_batches(ids: &[crate::model::MessageId], now_ms: u64) -> Vec<PurgeBatch> {
    const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
    const MAX_AGE_MS: u64 = 14 * 24 * 60 * 60 * 1000;
    const SAFETY_MS: u64 = 60_000;
    let (recent, old): (Vec<_>, Vec<_>) = ids.iter().copied().partition(|id| {
        let created_ms = (id.get() >> 22) + DISCORD_EPOCH_MS;
        now_ms.saturating_sub(created_ms).saturating_add(SAFETY_MS) < MAX_AGE_MS
    });
    let mut batches = Vec::new();
    for chunk in recent.chunks(100) {
        if chunk.len() == 1 {
            batches.push(PurgeBatch::Single(chunk[0]));
        } else {
            batches.push(PurgeBatch::Bulk(chunk.to_vec()));
        }
    }
    batches.extend(old.into_iter().map(PurgeBatch::Single));
    batches
}

async fn delete_batches<F, Fut>(batches: Vec<PurgeBatch>, mut delete: F) -> Result<usize>
where
    F: FnMut(PurgeBatch) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let mut deleted = 0;
    for batch in batches {
        let count = match &batch {
            PurgeBatch::Single(_) => 1,
            PurgeBatch::Bulk(ids) => ids.len(),
        };
        delete(batch).await?;
        deleted += count;
    }
    Ok(deleted)
}

fn public_thread(name: String) -> Result<serenity::builder::CreateThread<'static>> {
    if name.trim().is_empty() || name.chars().count() > 100 {
        return Err(Error::other(
            "thread name must contain 1..=100 characters and cannot be blank",
        ));
    }
    Ok(serenity::builder::CreateThread::new(name)
        .kind(serenity::model::channel::ChannelType::PublicThread))
}

fn private_thread(
    name: String,
    invitable: bool,
) -> Result<serenity::builder::CreateThread<'static>> {
    Ok(public_thread(name)?
        .kind(serenity::model::channel::ChannelType::PrivateThread)
        .invitable(invitable))
}

/// Unified response builder returned by [`Context::response`].
///
/// Chainable setters mirror discord.py's `send(content=..., embed=...,
/// view=...)`: [`content`](Self::content), [`embed`](Self::embed)
/// (repeatable, up to Discord's 10-embed limit),
/// [`view`](Self::view), [`components_v2`](Self::components_v2),
/// [`ephemeral`](Self::ephemeral) and [`file`](Self::file), finished by
/// [`send`](Self::send).
///
/// Routing matches the existing methods: an unacknowledged interaction
/// gets the initial response (Discord's 3-second window applies), an
/// acknowledged/deferred interaction gets a followup (or, for Components
/// V2, an edit of the original response), and a prefix context posts a
/// channel message where `ephemeral` falls back to public, exactly like
/// [`Context::send_ephemeral`].
///
/// Components V2 is mutually exclusive with content, embeds, views and
/// builder files on Discord: combining them makes [`send`](Self::send)
/// return an error instead of silently dropping fields. Attach files to
/// the layout itself with `ComponentsV2::attachment`.
///
/// The view is boxed (`Box<dyn InteractiveView>`) so the builder stays
/// non-generic; no `ViewHandle` is returned. Use
/// [`Context::send_view`] when you need the handle.
///
/// Like discord.py, where a Components V2 `LayoutView` is a view,
/// [`view`](Self::view) accepts either an interactive view or a
/// Components V2 layout; the builder routes each down its own payload
/// path. `view` and [`components_v2`](Self::components_v2) share one
/// slot, so the last call wins.
pub struct ResponseBuilder {
    ctx: Context,
    content: Option<String>,
    embeds: Vec<Embed>,
    view: Option<ViewValue>,
    ephemeral: bool,
    files: Vec<std::path::PathBuf>,
}

/// A view accepted by [`ResponseBuilder::view`]: an interactive view
/// (buttons/selects with callbacks) or a Components V2 layout, mirroring
/// discord.py where `LayoutView` is a `View`.
pub enum ViewValue {
    /// Interactive view; its components ride on a normal message.
    Interactive(Box<dyn InteractiveView>),
    /// Components V2 layout; sent with the `IS_COMPONENTS_V2` flag and
    /// mutually exclusive with content, embeds and builder files.
    ComponentsV2(crate::ui::ComponentsV2),
}

/// Conversion into [`ViewValue`] for [`ResponseBuilder::view`].
///
/// Implemented for every [`InteractiveView`] and for
/// [`ComponentsV2`](crate::ui::ComponentsV2), so
/// `ctx.response().view(layout).send().await` works with either.
pub trait IntoView {
    /// Convert into the representation used by the response builder.
    fn into_view_value(self) -> ViewValue;
}

impl<T: InteractiveView> IntoView for T {
    fn into_view_value(self) -> ViewValue {
        ViewValue::Interactive(Box::new(self))
    }
}

impl IntoView for crate::ui::ComponentsV2 {
    fn into_view_value(self) -> ViewValue {
        ViewValue::ComponentsV2(self)
    }
}

impl ResponseBuilder {
    /// Set the plain-text content.
    pub fn content(mut self, content: impl Into<String>) -> Self {
        self.content = Some(content.into());
        self
    }

    /// Append an embed. Repeatable; Discord accepts at most 10 per message.
    pub fn embed(mut self, embed: Embed) -> Self {
        self.embeds.push(embed);
        self
    }

    /// Attach a view: an interactive view (components ride on the
    /// message, handlers registered with the usual timeout cleanup) or
    /// a Components V2 layout, which routes exactly like
    /// [`components_v2`](Self::components_v2). Shares one slot with
    /// `components_v2`; the last call wins.
    pub fn view(mut self, view: impl IntoView) -> Self {
        self.view = Some(view.into_view_value());
        self
    }

    /// Send a Components V2 layout instead of content/embeds/view.
    /// Equivalent to `view(layout)`; shares the view slot, last call wins.
    pub fn components_v2(mut self, layout: crate::ui::ComponentsV2) -> Self {
        self.view = Some(ViewValue::ComponentsV2(layout));
        self
    }

    /// Only the invoker sees the response (interactions only; prefix
    /// contexts fall back to a public message). With Components V2 this
    /// must be the initial interaction response.
    pub fn ephemeral(mut self, ephemeral: bool) -> Self {
        self.ephemeral = ephemeral;
        self
    }

    /// Attach a local file by path, size-checked like
    /// [`Context::send_with_files`]. Repeatable.
    pub fn file(mut self, path: impl AsRef<std::path::Path>) -> Self {
        self.files.push(path.as_ref().to_path_buf());
        self
    }

    fn validate(&self) -> Result<()> {
        if matches!(self.view, Some(ViewValue::ComponentsV2(_)))
            && (self.content.is_some() || !self.embeds.is_empty() || !self.files.is_empty())
        {
            return Err(Error::other(
                "Components V2 cannot be combined with content, embeds or builder files;                  put text in the layout and attach files via ComponentsV2::attachment",
            ));
        }
        if self.embeds.len() > 10 {
            return Err(Error::other("a message carries at most 10 embeds"));
        }
        if self.view.is_none()
            && self.content.is_none()
            && self.embeds.is_empty()
            && self.files.is_empty()
        {
            return Err(Error::other(
                "response builder is empty: set content, embed, view, components_v2 or file",
            ));
        }
        Ok(())
    }

    async fn send_components_v2_layout(
        ephemeral: bool,
        ctx: &Context,
        layout: crate::ui::ComponentsV2,
    ) -> Result<Message> {
        if ctx.test_sink.is_some() {
            layout.into_parts()?;
            return Ok(ctx
                .record_test_message(RecordedKind::ComponentsV2, None, None, ephemeral)
                .expect("test sink checked above"));
        }
        if let Some(interaction) = &ctx.interaction {
            ctx.respond_components_v2_inner(layout, ephemeral).await?;
            return interaction.get_response(&ctx.http).await;
        }
        let receipt = ctx.send_components_v2(layout).await?;
        let mut message = Message::default();
        message.id = receipt.id;
        message.channel_id = receipt.channel_id;
        Ok(message)
    }

    /// Send the built response and return the created message (for
    /// Components V2 on a prefix context, a message carrying the receipt
    /// ID/channel; inspect layouts via `send_components_v2` when the raw
    /// JSON matters).
    pub async fn send(self) -> Result<Message> {
        self.validate()?;
        let ctx = self.ctx.clone();
        let view = match self.view {
            Some(ViewValue::ComponentsV2(layout)) => {
                return Self::send_components_v2_layout(self.ephemeral, &ctx, layout).await;
            }
            Some(ViewValue::Interactive(view)) => Some(view),
            None => None,
        };

        let components = view.as_ref().map(|view| view.components());
        if ctx.test_sink.is_some() {
            let kind = if self.ephemeral {
                RecordedKind::Ephemeral
            } else {
                RecordedKind::Send
            };
            let message = ctx
                .record_test_message(
                    kind,
                    self.content.clone(),
                    self.embeds.first().cloned(),
                    self.ephemeral,
                )
                .expect("test sink checked above");
            if let Some(view) = view {
                ctx.state
                    .ui
                    .register_boxed(message.clone(), view, ctx.clone())
                    .await;
            }
            return Ok(message);
        }

        let mut files = Vec::new();
        let limit = ctx.attachment_size_limit();
        for path in &self.files {
            files.push(
                super::uploads::read_attachment(path, limit)
                    .await
                    .map_err(|error| {
                        Error::other(format!(
                            "cannot read attachment {}: {error}",
                            path.display()
                        ))
                    })?,
            );
        }
        let embeds: Vec<CreateEmbed> = self
            .embeds
            .iter()
            .map(|embed| embed.to_serenity())
            .collect();
        let message = if let Some(interaction) = &ctx.interaction {
            ctx.interaction_reply(
                interaction,
                self.content.clone(),
                embeds,
                ReplyOptions {
                    ephemeral: self.ephemeral,
                    components,
                    files,
                    poll: None,
                },
            )
            .await?
        } else {
            let mut builder = serenity::builder::CreateMessage::new().add_files(files);
            if let Some(content) = &self.content {
                builder = builder.content(content.clone());
            }
            if !embeds.is_empty() {
                builder = builder.embeds(embeds);
            }
            if let Some(components) = components {
                builder = builder.components(components);
            }
            ctx.channel_id()
                .send_message(&ctx.http, builder)
                .await
                .map_err(api_err)?
        };
        if let Some(view) = view {
            ctx.state
                .ui
                .register_boxed(message.clone(), view, ctx.clone())
                .await;
        }
        Ok(message)
    }
}

#[cfg(test)]
mod moderation_tests {
    use super::*;
    use crate::model::MessageId;
    use std::time::Duration;

    #[test]
    fn deferred_poll_routing_preserves_initial_and_real_followups() {
        let mut state = ReplyState::default();
        assert!(!state.edit_deferred_poll(false, true)); // initial response
        assert!(!state.edit_deferred_poll(true, true)); // genuine followup
        state.deferred_pending = true; // successful defer
        assert!(state.edit_deferred_poll(true, true)); // PATCH original
        assert!(!state.edit_deferred_poll(true, false)); // ordinary message

        // A pending flag is retained until successful completion, allowing retry.
        assert!(state.edit_deferred_poll(true, true));
        state.deferred_pending = false; // successful completion, text or poll
        assert!(!state.edit_deferred_poll(true, true));
    }

    #[tokio::test]
    async fn reply_state_is_shared_and_serialized_between_context_clones() {
        let http = Arc::new(serenity::http::Http::new("unused-in-offline-tests"));
        let cache = Arc::new(serenity::cache::Cache::default());
        let state = Arc::new(BotState::new(
            crate::http::Http::new(http.clone()),
            crate::cache::Cache::new(cache.clone()),
            vec![],
        ));
        let ctx = Context::new_prefix(
            Message::default(),
            String::new(),
            "test".into(),
            state,
            http,
            cache,
        );
        let clone = ctx.clone();
        let mut guard = ctx.response_lock.lock().await;
        guard.deferred_pending = true;
        ctx.responded.store(true, Ordering::SeqCst);
        assert!(clone.response_lock.try_lock().is_err());
        drop(guard);
        assert!(clone
            .response_lock
            .lock()
            .await
            .edit_deferred_poll(clone.responded.load(Ordering::SeqCst), true,));
        clone.response_lock.lock().await.deferred_pending = false;
        assert!(!ctx
            .response_lock
            .lock()
            .await
            .edit_deferred_poll(true, true));
    }

    fn offline_context() -> Context {
        let http = Arc::new(serenity::http::Http::new("unused-in-offline-tests"));
        let cache = Arc::new(serenity::cache::Cache::default());
        let state = Arc::new(BotState::new(
            crate::http::Http::new(http.clone()),
            crate::cache::Cache::new(cache.clone()),
            vec![],
        ));
        Context::new_prefix(
            Message::default(),
            String::new(),
            "test".into(),
            state,
            http,
            cache,
        )
    }

    #[test]
    fn response_builder_validation() {
        use crate::ui::components_v2::{ComponentsV2, TextDisplay};
        let ctx = offline_context();
        assert!(ctx.response().validate().is_err());
        assert!(ctx.response().content("hi").validate().is_ok());
        assert!(ctx
            .response()
            .embed(Embed::new().title("t"))
            .embed(Embed::new().title("u"))
            .validate()
            .is_ok());
        let layout = || ComponentsV2::new().component(TextDisplay::new("x"));
        assert!(ctx.response().components_v2(layout()).validate().is_ok());
        // view(layout) is the same slot: valid alone, conflict with content.
        assert!(ctx.response().view(layout()).validate().is_ok());
        assert!(ctx
            .response()
            .content("hi")
            .view(layout())
            .validate()
            .is_err());
        assert!(ctx
            .response()
            .view(layout())
            .ephemeral(true)
            .validate()
            .is_ok());
        let conflict = ctx.response().content("hi").components_v2(layout());
        assert!(conflict
            .validate()
            .unwrap_err()
            .to_string()
            .contains("Components V2 cannot be combined"));
        let conflict = ctx
            .response()
            .embed(Embed::new().title("t"))
            .components_v2(layout());
        assert!(conflict.validate().is_err());
        let conflict = ctx.response().file("x.txt").components_v2(layout());
        assert!(conflict.validate().is_err());
        let mut builder = ctx.response();
        for _ in 0..11 {
            builder = builder.embed(Embed::new().title("t"));
        }
        assert!(builder.validate().is_err());
    }

    #[test]
    fn poll_validation_enforces_discord_limits() {
        let valid_answers = vec!["Phở".to_owned(), "Cơm".to_owned()];
        assert!(validate_poll("Lunch?", &valid_answers, Duration::from_secs(3600)).is_ok());
        assert!(validate_poll(
            "Lunch?",
            &valid_answers,
            Duration::from_secs(32 * 24 * 3600)
        )
        .is_ok());
        assert!(validate_poll("  ", &valid_answers, Duration::from_secs(3600)).is_err());
        assert!(
            validate_poll(&"q".repeat(301), &valid_answers, Duration::from_secs(3600)).is_err()
        );
        assert!(validate_poll("Lunch?", &valid_answers, Duration::from_secs(3600)).is_ok());
        assert!(validate_poll(
            "Lunch?",
            &["a".repeat(55), "answer".into()],
            Duration::from_secs(3600),
        )
        .is_ok());
        assert!(validate_poll(
            "Lunch?",
            &["a".repeat(56), "answer".into()],
            Duration::from_secs(3600),
        )
        .is_err());
        assert!(validate_poll("Lunch?", &[], Duration::from_secs(3600)).is_err());
        assert!(validate_poll("Lunch?", &["one".into()], Duration::from_secs(3600)).is_err());
        assert!(validate_poll(
            "Lunch?",
            &(0..11).map(|n| n.to_string()).collect::<Vec<_>>(),
            Duration::from_secs(3600),
        )
        .is_err());
        assert!(validate_poll(
            "Lunch?",
            &["one".into(), "  ".into()],
            Duration::from_secs(3600)
        )
        .is_err());
        assert!(validate_poll("Lunch?", &valid_answers, Duration::from_secs(3599)).is_err());
        assert!(validate_poll("Lunch?", &valid_answers, Duration::from_secs(3601)).is_err());
        assert!(validate_poll(
            "Lunch?",
            &valid_answers,
            Duration::from_secs(33 * 24 * 3600)
        )
        .is_err());
        assert!(validate_poll("Lunch?", &valid_answers, Duration::MAX).is_err());
    }

    #[test]
    fn poll_payload_maps_question_answers_duration_and_multiple_choice() {
        let answers = ["Phở", "Cơm tấm", "Bún bò"]
            .into_iter()
            .map(|text| CreatePollAnswer::new().text(text))
            .collect();
        let payload = serenity::json::to_value(
            CreatePoll::new()
                .question("Trưa nay ăn gì?")
                .answers(answers)
                .duration(Duration::from_secs(3600))
                .allow_multiselect(),
        )
        .unwrap();
        assert_eq!(payload["question"]["text"], "Trưa nay ăn gì?");
        assert_eq!(payload["answers"].as_array().unwrap().len(), 3);
        assert_eq!(payload["answers"][0]["poll_media"]["text"], "Phở");
        assert_eq!(payload["duration"], 1);
        assert_eq!(payload["allow_multiselect"], true);
    }

    #[test]
    fn timeout_duration_limits_and_payloads() {
        let now = 1_800_000_000_000;
        let max = Duration::from_secs(28 * 24 * 60 * 60);
        let until = timeout_until(max, now).unwrap();
        assert_eq!(
            until.unix_timestamp(),
            (now / 1000) as i64 + max.as_secs() as i64
        );
        assert!(timeout_until(Duration::ZERO, now).is_err());
        assert!(timeout_until(max + Duration::from_nanos(1), now).is_err());
        assert!(timeout_until(Duration::MAX, now).is_err());
        assert!(timeout_until(Duration::from_secs(1), u64::MAX).is_err());
        assert!(timeout_until(Duration::from_secs(1), i64::MAX as u64).is_err());
        let tiny = timeout_until(Duration::from_nanos(1), now).unwrap();
        assert_eq!(
            tiny,
            crate::model::Timestamp::from_millis(now as i64 + 1).unwrap()
        );
        let set = serenity::json::to_value(
            serenity::builder::EditMember::new().disable_communication_until_datetime(until),
        )
        .unwrap();
        assert!(set["communication_disabled_until"].is_string());
        let clear =
            serenity::json::to_value(serenity::builder::EditMember::new().enable_communication())
                .unwrap();
        assert!(clear.get("communication_disabled_until").unwrap().is_null());
    }

    fn snowflake(created_ms: u64, sequence: u64) -> MessageId {
        MessageId::new(((created_ms - 1_420_070_400_000) << 22) | sequence)
    }

    #[test]
    fn purge_batch_sizes_and_singletons() {
        let now = 1_800_000_000_000;
        let ids: Vec<_> = (1..=205).map(|n| snowflake(now - 1000, n)).collect();
        let batches = purge_batches(&ids, now);
        assert_eq!(batches.len(), 3);
        assert!(matches!(&batches[0], PurgeBatch::Bulk(ids) if ids.len() == 100));
        assert!(matches!(&batches[1], PurgeBatch::Bulk(ids) if ids.len() == 100));
        assert!(matches!(&batches[2], PurgeBatch::Bulk(ids) if ids.len() == 5));
        assert_eq!(
            purge_batches(&ids[..1], now),
            vec![PurgeBatch::Single(ids[0])]
        );
        assert!(purge_batches(&[], now).is_empty());
        assert!(matches!(
            purge_batches(&ids[..101], now).last(),
            Some(PurgeBatch::Single(_))
        ));
    }

    #[test]
    fn poll_voter_page_limits() {
        assert!(validate_voter_limit(0).is_err());
        assert!(validate_voter_limit(1).is_ok());
        assert!(validate_voter_limit(100).is_ok());
        assert!(validate_voter_limit(101).is_err());
    }

    #[test]
    fn private_thread_payload_and_validation() {
        for invitable in [false, true] {
            let payload =
                serde_json::to_value(private_thread("Private".into(), invitable).unwrap()).unwrap();
            assert_eq!(payload["type"], 12);
            assert_eq!(payload["invitable"], invitable);
        }
        assert!(private_thread(" ".into(), true).is_err());
        assert!(private_thread("x".repeat(101), false).is_err());
    }

    #[test]
    fn purge_fourteen_day_boundary_uses_individual_deletes() {
        let now = 1_800_000_000_000;
        let boundary = now - 14 * 24 * 60 * 60 * 1000;
        let old = snowflake(boundary - 1, 1);
        let exact = snowflake(boundary, 2);
        let just_under = snowflake(boundary + 1, 3);
        let safety_edge = snowflake(boundary + 60_000, 4);
        let safe_a = snowflake(boundary + 60_001, 5);
        let safe_b = snowflake(now - 1000, 6);
        let batches = purge_batches(&[old, exact, just_under, safety_edge, safe_a, safe_b], now);
        assert_eq!(
            batches,
            vec![
                PurgeBatch::Bulk(vec![safe_a, safe_b]),
                PurgeBatch::Single(old),
                PurgeBatch::Single(exact),
                PurgeBatch::Single(just_under),
                PurgeBatch::Single(safety_edge)
            ]
        );
    }

    #[tokio::test]
    async fn purge_counts_only_success_and_stops_on_error() {
        let ids = [MessageId::new(1), MessageId::new(2), MessageId::new(3)];
        let count = delete_batches(
            vec![
                PurgeBatch::Bulk(ids[..2].to_vec()),
                PurgeBatch::Single(ids[2]),
            ],
            |_| async { Ok(()) },
        )
        .await
        .unwrap();
        assert_eq!(count, 3);
        let mut calls = 0;
        let result = delete_batches(ids.into_iter().map(PurgeBatch::Single).collect(), |_| {
            calls += 1;
            let fail = calls == 2;
            async move {
                if fail {
                    Err(Error::other("delete failed"))
                } else {
                    Ok(())
                }
            }
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls, 2);
        assert_eq!(
            delete_batches(vec![], |_| async { Ok(()) }).await.unwrap(),
            0
        );
    }

    #[test]
    fn forbidden_maps_to_friendly_framework_permission_error() {
        let error = moderation_status_error(
            Some(403),
            "MANAGE_MESSAGES",
            Error::other("upstream details"),
        );
        assert!(matches!(
            error,
            Error::Check(crate::error::CheckError::BotMissingPermission { .. })
        ));
        let text = error.to_string();
        assert!(text.contains("MANAGE_MESSAGES"));
        assert!(text.contains("403"));
        for status in [Some(400), Some(404), Some(429), None] {
            let error = moderation_status_error(
                status,
                "MANAGE_MESSAGES",
                Error::other("upstream details"),
            );
            assert_eq!(error.to_string(), "upstream details");
        }
        let error = moderation_error(
            serenity::Error::Other("transport failed"),
            "MANAGE_MESSAGES",
        );
        assert!(matches!(error, Error::Api(_)));
    }

    #[test]
    fn thread_is_explicitly_public_and_name_is_validated() {
        let payload =
            serenity::json::to_value(public_thread("Discussion".into()).unwrap()).unwrap();
        assert_eq!(payload["name"], "Discussion");
        assert_eq!(payload["type"], 11);
        assert!(public_thread("".into()).is_err());
        assert!(public_thread("  ".into()).is_err());
        assert!(public_thread("x".repeat(101)).is_err());
        assert!(public_thread("é".repeat(100)).is_ok());
    }
}

#[cfg(test)]
mod parity_tests {
    use super::*;

    #[test]
    fn parity_fixture_poll_create() {
        let input: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/parity/poll.input.json"
        ))
        .unwrap();
        let answers = input["answers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect();
        let poll = poll_builder(
            input["question"].as_str().unwrap().into(),
            answers,
            std::time::Duration::from_secs(input["duration_seconds"].as_u64().unwrap()),
            input["multiple"].as_bool().unwrap(),
        )
        .unwrap();
        let actual = serde_json::to_value(poll).unwrap();
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/parity/poll.expected.json"
        ))
        .unwrap();
        assert_eq!(actual, expected);
    }
}
