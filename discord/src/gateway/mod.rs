//! Gateway abstraction.
//!
//! The gateway module defines the [`EventHandler`] trait that user code
//! implements to receive Discord events, plus the [`Intents`] re-export for
//! configuring which events the bot receives.

use async_trait::async_trait;
use serenity::model::application::Interaction;
use serenity::model::channel::{GuildChannel, Message, PartialGuildChannel, Reaction};
use serenity::model::event::{
    GuildMemberUpdateEvent, InviteCreateEvent, InviteDeleteEvent, MessageUpdateEvent,
};
use serenity::model::gateway::Ready;
use serenity::model::guild::{Guild, Member, Role};
use serenity::model::id::{ChannelId, GuildId, MessageId, RoleId};
use serenity::model::user::User;

pub use serenity::model::gateway::GatewayIntents as Intents;

/// The context passed to every gateway event handler.
///
/// This is a thin wrapper so we can evolve the type without breaking the public
/// API when Serenity changes.
pub type EventContext = serenity::client::Context;

/// Implement this trait to handle Discord gateway events.
///
/// Every method has a default no-op implementation — override only what you
/// need, exactly like `discord.py`'s `discord.Client` subclassing.
///
/// # Example
///
/// ```rust
/// use discord::prelude::{async_trait, Message};
/// use discord::gateway::{EventContext, EventHandler};
/// use discord::serenity::model::gateway::Ready;
/// struct MyHandler;
///
/// #[async_trait]
/// impl EventHandler for MyHandler {
///     async fn ready(&self, _ctx: EventContext, ready: Ready) {
///         println!("Logged in as {}", ready.user.name);
///     }
///     async fn message(&self, ctx: EventContext, msg: Message) {
///         if msg.content == "!ping" {
///             msg.channel_id.say(&ctx.http, "pong").await.ok();
///         }
///     }
/// }
/// let _handler = MyHandler; // Register with Client::build in your application.
/// ```
#[async_trait]
pub trait EventHandler: Send + Sync + 'static {
    // ── Lifecycle ──────────────────────────────────────────────────────────────

    /// Fired when the bot is ready (discord.py: `on_ready`).
    async fn ready(&self, _ctx: EventContext, _ready: Ready) {}

    // ── Messages ───────────────────────────────────────────────────────────────

    /// A new message was created (discord.py: `on_message`).
    async fn message(&self, _ctx: EventContext, _message: Message) {}

    /// A message was edited (discord.py: `on_message_edit`).
    async fn message_update(
        &self,
        _ctx: EventContext,
        _old: Option<Message>,
        _new: Option<Message>,
        _event: MessageUpdateEvent,
    ) {
    }

    /// A message was deleted (discord.py: `on_message_delete`).
    async fn message_delete(
        &self,
        _ctx: EventContext,
        _channel_id: ChannelId,
        _message_id: MessageId,
        _guild_id: Option<GuildId>,
    ) {
    }

    /// A reaction was added to a message (discord.py: `on_reaction_add`).
    async fn reaction_add(&self, _ctx: EventContext, _reaction: Reaction) {}

    /// A reaction was removed from a message (discord.py: `on_reaction_remove`).
    async fn reaction_remove(&self, _ctx: EventContext, _reaction: Reaction) {}

    // ── Guilds ─────────────────────────────────────────────────────────────────

    /// The bot joined a guild (discord.py: `on_guild_join`).
    async fn guild_create(&self, _ctx: EventContext, _guild: Guild, _is_new: Option<bool>) {}

    /// The bot was removed from a guild (discord.py: `on_guild_remove`).
    async fn guild_delete(
        &self,
        _ctx: EventContext,
        _incomplete: serenity::model::guild::UnavailableGuild,
        _full: Option<Guild>,
    ) {
    }

    // ── Members ────────────────────────────────────────────────────────────────

    /// A member joined a guild (discord.py: `on_member_join`).
    async fn guild_member_addition(&self, _ctx: EventContext, _member: Member) {}

    /// A member left a guild (discord.py: `on_member_remove`).
    async fn guild_member_removal(
        &self,
        _ctx: EventContext,
        _guild_id: GuildId,
        _user: User,
        _member_data: Option<Member>,
    ) {
    }

    /// A member's cached guild data changed (for example nickname or roles).
    async fn guild_member_update(
        &self,
        _ctx: EventContext,
        _old: Option<Member>,
        _new: Option<Member>,
        _event: GuildMemberUpdateEvent,
    ) {
    }

    /// A role was created in a guild.
    async fn guild_role_create(&self, _ctx: EventContext, _new: Role) {}

    /// A role was deleted from a guild.
    async fn guild_role_delete(
        &self,
        _ctx: EventContext,
        _guild_id: GuildId,
        _removed_role_id: RoleId,
        _removed_role: Option<Role>,
    ) {
    }

    /// An invite was created.
    async fn invite_create(&self, _ctx: EventContext, _invite: InviteCreateEvent) {}

    /// An invite was deleted.
    async fn invite_delete(&self, _ctx: EventContext, _invite: InviteDeleteEvent) {}

    /// A thread was created or the current bot joined it.
    async fn thread_create(&self, _ctx: EventContext, _thread: GuildChannel) {}

    /// A thread was deleted.
    async fn thread_delete(
        &self,
        _ctx: EventContext,
        _thread: PartialGuildChannel,
        _full_thread: Option<GuildChannel>,
    ) {
    }

    // ── Voice ──────────────────────────────────────────────────────────────────

    /// A member joined, moved, left, or changed mute/deaf state.
    ///
    /// `new` always retains user/guild IDs, even on leave or a cache miss.
    /// `old` is unavailable when Serenity did not cache the previous state.
    async fn voice_state_update(
        &self,
        _ctx: EventContext,
        _old: Option<crate::model::VoiceState>,
        _new: crate::model::VoiceState,
    ) {
    }

    // ── AutoMod ──────────────────────────────────────────────────────────────

    /// An AutoMod rule was created in a guild.
    async fn auto_moderation_rule_create(
        &self,
        _ctx: EventContext,
        _rule: crate::model::AutoModRule,
    ) {
    }

    /// An AutoMod rule was updated in a guild.
    async fn auto_moderation_rule_update(
        &self,
        _ctx: EventContext,
        _rule: crate::model::AutoModRule,
    ) {
    }

    /// An AutoMod rule was deleted from a guild.
    async fn auto_moderation_rule_delete(
        &self,
        _ctx: EventContext,
        _rule: crate::model::AutoModRule,
    ) {
    }

    /// An AutoMod rule executed an action on a message or member.
    async fn auto_moderation_action_execution(
        &self,
        _ctx: EventContext,
        _execution: crate::model::AutoModActionExecution,
    ) {
    }

    // ── Sự kiện mở rộng (đợt bổ sung) ─────────────────────────────────────────

    /// The session resumed after a reconnect.
    async fn resume(&self, _ctx: EventContext, _event: crate::model::ResumedEvent) {}

    /// The cache finished loading the initial guild list.
    async fn cache_ready(&self, _ctx: EventContext, _guilds: Vec<crate::model::GuildId>) {}

    /// All shards in this process are ready.
    async fn shards_ready(&self, _ctx: EventContext, _total_shards: u32) {}

    /// A shard changed connection stage (connecting, identifying, ready...).
    async fn shard_stage_update(
        &self,
        _ctx: EventContext,
        _event: crate::model::ShardStageUpdateEvent,
    ) {
    }

    /// Every gateway event, before typed dispatch (the raw hook; fires for all events, cached or not).
    async fn raw_event(&self, _ctx: EventContext, _event: crate::model::GatewayEvent) {}

    /// A channel was created.
    async fn channel_create(&self, _ctx: EventContext, _channel: crate::model::GuildChannel) {}

    /// A category was created.
    async fn category_create(&self, _ctx: EventContext, _category: crate::model::GuildChannel) {}

    /// A category was deleted.
    async fn category_delete(&self, _ctx: EventContext, _category: crate::model::GuildChannel) {}

    /// A channel was deleted; `messages` holds its cached messages if available.
    async fn channel_delete(
        &self,
        _ctx: EventContext,
        _channel: crate::model::GuildChannel,
        _messages: Option<Vec<crate::model::Message>>,
    ) {
    }

    /// A channel was updated.
    async fn channel_update(
        &self,
        _ctx: EventContext,
        _old: Option<crate::model::GuildChannel>,
        _new: crate::model::GuildChannel,
    ) {
    }

    /// The pins of a channel changed.
    async fn channel_pins_update(
        &self,
        _ctx: EventContext,
        _pin: crate::model::ChannelPinsUpdateEvent,
    ) {
    }

    /// A guild's settings were updated.
    async fn guild_update(
        &self,
        _ctx: EventContext,
        _old: Option<crate::model::Guild>,
        _new: crate::model::PartialGuild,
    ) {
    }

    /// A user was banned from a guild.
    async fn guild_ban_addition(
        &self,
        _ctx: EventContext,
        _guild_id: crate::model::GuildId,
        _banned_user: crate::model::User,
    ) {
    }

    /// A user was unbanned from a guild.
    async fn guild_ban_removal(
        &self,
        _ctx: EventContext,
        _guild_id: crate::model::GuildId,
        _unbanned_user: crate::model::User,
    ) {
    }

    /// A guild's emojis changed; carries the full new set.
    async fn guild_emojis_update(
        &self,
        _ctx: EventContext,
        _guild_id: crate::model::GuildId,
        _current_state: std::collections::HashMap<crate::model::EmojiId, crate::model::Emoji>,
    ) {
    }

    /// A guild's stickers changed; carries the full new set.
    async fn guild_stickers_update(
        &self,
        _ctx: EventContext,
        _guild_id: crate::model::GuildId,
        _current_state: std::collections::HashMap<crate::model::StickerId, crate::model::Sticker>,
    ) {
    }

    /// A guild's integrations changed.
    async fn guild_integrations_update(
        &self,
        _ctx: EventContext,
        _guild_id: crate::model::GuildId,
    ) {
    }

    /// A chunk of guild members was received.
    async fn guild_members_chunk(
        &self,
        _ctx: EventContext,
        _chunk: crate::model::GuildMembersChunkEvent,
    ) {
    }

    /// A role was updated.
    async fn guild_role_update(
        &self,
        _ctx: EventContext,
        _old: Option<crate::model::Role>,
        _new: crate::model::Role,
    ) {
    }

    /// A new audit log entry was created.
    async fn guild_audit_log_entry_create(
        &self,
        _ctx: EventContext,
        _entry: crate::model::AuditLogEntry,
        _guild_id: crate::model::GuildId,
    ) {
    }

    /// An integration was created in a guild.
    async fn integration_create(
        &self,
        _ctx: EventContext,
        _integration: crate::model::Integration,
    ) {
    }

    /// An integration was updated.
    async fn integration_update(
        &self,
        _ctx: EventContext,
        _integration: crate::model::Integration,
    ) {
    }

    /// An integration was deleted from a guild.
    async fn integration_delete(
        &self,
        _ctx: EventContext,
        _integration_id: crate::model::IntegrationId,
        _guild_id: crate::model::GuildId,
        _application_id: Option<crate::model::ApplicationId>,
    ) {
    }

    /// A channel's webhooks changed.
    async fn webhook_update(
        &self,
        _ctx: EventContext,
        _guild_id: crate::model::GuildId,
        _belongs_to_channel_id: crate::model::ChannelId,
    ) {
    }

    /// A user's presence (status/activity) changed.
    async fn presence_update(&self, _ctx: EventContext, _new_data: crate::model::Presence) {}

    /// A batch of presences was received (sent on connect for large guilds).
    async fn presence_replace(&self, _ctx: EventContext, _presences: Vec<crate::model::Presence>) {}

    /// A user started typing.
    async fn typing_start(&self, _ctx: EventContext, _event: crate::model::TypingStartEvent) {}

    /// The bot's own user profile changed.
    async fn user_update(
        &self,
        _ctx: EventContext,
        _old: Option<crate::model::CurrentUser>,
        _new: crate::model::CurrentUser,
    ) {
    }

    /// Multiple messages were deleted at once.
    async fn message_delete_bulk(
        &self,
        _ctx: EventContext,
        _channel_id: crate::model::ChannelId,
        _multiple_deleted_messages_ids: Vec<crate::model::MessageId>,
        _guild_id: Option<crate::model::GuildId>,
    ) {
    }

    /// All reactions were removed from a message.
    async fn reaction_remove_all(
        &self,
        _ctx: EventContext,
        _channel_id: crate::model::ChannelId,
        _removed_from_message_id: crate::model::MessageId,
    ) {
    }

    /// All reactions of one emoji were removed from a message.
    async fn reaction_remove_emoji(
        &self,
        _ctx: EventContext,
        _removed_reactions: crate::model::Reaction,
    ) {
    }

    /// A user voted in a poll.
    async fn poll_vote_add(
        &self,
        _ctx: EventContext,
        _event: crate::model::MessagePollVoteAddEvent,
    ) {
    }

    /// A user removed their poll vote.
    async fn poll_vote_remove(
        &self,
        _ctx: EventContext,
        _event: crate::model::MessagePollVoteRemoveEvent,
    ) {
    }

    /// An application command's permissions were updated in a guild.
    async fn command_permissions_update(
        &self,
        _ctx: EventContext,
        _permission: crate::model::CommandPermissions,
    ) {
    }

    /// A thread was updated.
    async fn thread_update(
        &self,
        _ctx: EventContext,
        _old: Option<crate::model::GuildChannel>,
        _new: crate::model::GuildChannel,
    ) {
    }

    /// The thread list of a guild was synchronized.
    async fn thread_list_sync(
        &self,
        _ctx: EventContext,
        _thread_list_sync: crate::model::ThreadListSyncEvent,
    ) {
    }

    /// The bot's own thread membership changed.
    async fn thread_member_update(
        &self,
        _ctx: EventContext,
        _thread_member: crate::model::ThreadMember,
    ) {
    }

    /// Thread members were added or removed.
    async fn thread_members_update(
        &self,
        _ctx: EventContext,
        _thread_members_update: crate::model::ThreadMembersUpdateEvent,
    ) {
    }

    /// A scheduled event was created.
    async fn guild_scheduled_event_create(
        &self,
        _ctx: EventContext,
        _event: crate::model::ScheduledEvent,
    ) {
    }

    /// A scheduled event was updated.
    async fn guild_scheduled_event_update(
        &self,
        _ctx: EventContext,
        _event: crate::model::ScheduledEvent,
    ) {
    }

    /// A scheduled event was deleted.
    async fn guild_scheduled_event_delete(
        &self,
        _ctx: EventContext,
        _event: crate::model::ScheduledEvent,
    ) {
    }

    /// A user showed interest in a scheduled event.
    async fn guild_scheduled_event_user_add(
        &self,
        _ctx: EventContext,
        _subscribed: crate::model::GuildScheduledEventUserAddEvent,
    ) {
    }

    /// A user removed their interest in a scheduled event.
    async fn guild_scheduled_event_user_remove(
        &self,
        _ctx: EventContext,
        _unsubscribed: crate::model::GuildScheduledEventUserRemoveEvent,
    ) {
    }

    /// A stage instance started.
    async fn stage_instance_create(
        &self,
        _ctx: EventContext,
        _stage_instance: crate::model::StageInstance,
    ) {
    }

    /// A stage instance was updated.
    async fn stage_instance_update(
        &self,
        _ctx: EventContext,
        _stage_instance: crate::model::StageInstance,
    ) {
    }

    /// A stage instance ended.
    async fn stage_instance_delete(
        &self,
        _ctx: EventContext,
        _stage_instance: crate::model::StageInstance,
    ) {
    }

    /// A guild's soundboard sounds were received.
    async fn soundboard_sounds(
        &self,
        _ctx: EventContext,
        _event: crate::model::SoundboardSoundsEvent,
    ) {
    }

    /// A soundboard sound was created.
    async fn soundboard_sound_create(
        &self,
        _ctx: EventContext,
        _event: crate::model::SoundboardSoundCreateEvent,
    ) {
    }

    /// A soundboard sound was updated.
    async fn soundboard_sound_update(
        &self,
        _ctx: EventContext,
        _event: crate::model::SoundboardSoundUpdateEvent,
    ) {
    }

    /// Multiple soundboard sounds were updated.
    async fn soundboard_sounds_update(
        &self,
        _ctx: EventContext,
        _event: crate::model::SoundboardSoundsUpdateEvent,
    ) {
    }

    /// A soundboard sound was deleted.
    async fn soundboard_sound_delete(
        &self,
        _ctx: EventContext,
        _event: crate::model::SoundboardSoundDeleteEvent,
    ) {
    }

    /// A guild's voice server changed (endpoint/token rotation).
    async fn voice_server_update(
        &self,
        _ctx: EventContext,
        _event: crate::model::VoiceServerUpdateEvent,
    ) {
    }

    /// A voice channel's status text changed.
    async fn voice_channel_status_update(
        &self,
        _ctx: EventContext,
        _old: Option<String>,
        _status: Option<String>,
        _id: crate::model::ChannelId,
        _guild_id: crate::model::GuildId,
    ) {
    }

    /// An entitlement was created.
    async fn entitlement_create(
        &self,
        _ctx: EventContext,
        _entitlement: crate::model::Entitlement,
    ) {
    }

    /// An entitlement was updated.
    async fn entitlement_update(
        &self,
        _ctx: EventContext,
        _entitlement: crate::model::Entitlement,
    ) {
    }

    /// An entitlement was deleted.
    async fn entitlement_delete(
        &self,
        _ctx: EventContext,
        _entitlement: crate::model::Entitlement,
    ) {
    }

    // ── Interactions ───────────────────────────────────────────────────────────

    /// Any interaction was received (discord.py: `on_interaction`).
    ///
    /// The framework's own interaction dispatcher runs before this, so
    /// registered slash commands and UI components are handled automatically.
    /// Override this only if you need raw access.
    async fn interaction_create(&self, _ctx: EventContext, _interaction: Interaction) {}
}

/// Log a callback failure without involving command error handlers.
///
/// Used by macro-generated gateway constructors and cog listeners.
#[doc(hidden)]
pub fn report_event_result(event: &str, result: crate::error::Result<()>) {
    if let Err(error) = result {
        tracing::error!(event, %error, "gateway event callback failed");
    }
}

/// Internal fan-out preserving registration order for independent listeners.
pub(crate) struct EventHandlers(pub Vec<std::sync::Arc<dyn EventHandler>>);

macro_rules! forward_events {
    ($( $method:ident($($arg:ident: $ty:ty),*) );* $(;)?) => {
        #[async_trait]
        impl EventHandler for EventHandlers {
            $(async fn $method(&self, $($arg: $ty),*) {
                for handler in &self.0 {
                    handler.$method($($arg.clone()),*).await;
                }
            })*
        }
    };
}

forward_events! {
    ready(ctx: EventContext, ready: Ready);
    message(ctx: EventContext, message: Message);
    message_update(ctx: EventContext, old: Option<Message>, new: Option<Message>, event: MessageUpdateEvent);
    message_delete(ctx: EventContext, channel: ChannelId, message: MessageId, guild: Option<GuildId>);
    reaction_add(ctx: EventContext, reaction: Reaction);
    reaction_remove(ctx: EventContext, reaction: Reaction);
    guild_create(ctx: EventContext, guild: Guild, is_new: Option<bool>);
    guild_delete(ctx: EventContext, incomplete: serenity::model::guild::UnavailableGuild, full: Option<Guild>);
    guild_member_addition(ctx: EventContext, member: Member);
    guild_member_removal(ctx: EventContext, guild: GuildId, user: User, member: Option<Member>);
    guild_member_update(ctx: EventContext, old: Option<Member>, new: Option<Member>, event: GuildMemberUpdateEvent);
    guild_role_create(ctx: EventContext, role: Role);
    guild_role_delete(ctx: EventContext, guild: GuildId, id: RoleId, role: Option<Role>);
    invite_create(ctx: EventContext, invite: InviteCreateEvent);
    invite_delete(ctx: EventContext, invite: InviteDeleteEvent);
    thread_create(ctx: EventContext, thread: GuildChannel);
    thread_delete(ctx: EventContext, thread: PartialGuildChannel, full: Option<GuildChannel>);
    voice_state_update(ctx: EventContext, old: Option<crate::model::VoiceState>, new: crate::model::VoiceState);
    auto_moderation_rule_create(ctx: EventContext, rule: crate::model::AutoModRule);
    auto_moderation_rule_update(ctx: EventContext, rule: crate::model::AutoModRule);
    auto_moderation_rule_delete(ctx: EventContext, rule: crate::model::AutoModRule);
    auto_moderation_action_execution(ctx: EventContext, execution: crate::model::AutoModActionExecution);
    resume(ctx: EventContext, event: crate::model::ResumedEvent);
    cache_ready(ctx: EventContext, guilds: Vec<crate::model::GuildId>);
    shards_ready(ctx: EventContext, total_shards: u32);
    shard_stage_update(ctx: EventContext, event: crate::model::ShardStageUpdateEvent);
    raw_event(ctx: EventContext, event: crate::model::GatewayEvent);
    channel_create(ctx: EventContext, channel: crate::model::GuildChannel);
    category_create(ctx: EventContext, category: crate::model::GuildChannel);
    category_delete(ctx: EventContext, category: crate::model::GuildChannel);
    channel_delete(ctx: EventContext, channel: crate::model::GuildChannel, messages: Option<Vec<crate::model::Message>>);
    channel_update(ctx: EventContext, old: Option<crate::model::GuildChannel>, new: crate::model::GuildChannel);
    channel_pins_update(ctx: EventContext, pin: crate::model::ChannelPinsUpdateEvent);
    guild_update(ctx: EventContext, old: Option<crate::model::Guild>, new: crate::model::PartialGuild);
    guild_ban_addition(ctx: EventContext, guild_id: crate::model::GuildId, banned_user: crate::model::User);
    guild_ban_removal(ctx: EventContext, guild_id: crate::model::GuildId, unbanned_user: crate::model::User);
    guild_emojis_update(ctx: EventContext, guild_id: crate::model::GuildId, current_state: std::collections::HashMap<crate::model::EmojiId, crate::model::Emoji>);
    guild_stickers_update(ctx: EventContext, guild_id: crate::model::GuildId, current_state: std::collections::HashMap<crate::model::StickerId, crate::model::Sticker>);
    guild_integrations_update(ctx: EventContext, guild_id: crate::model::GuildId);
    guild_members_chunk(ctx: EventContext, chunk: crate::model::GuildMembersChunkEvent);
    guild_role_update(ctx: EventContext, old: Option<crate::model::Role>, new: crate::model::Role);
    guild_audit_log_entry_create(ctx: EventContext, entry: crate::model::AuditLogEntry, guild_id: crate::model::GuildId);
    integration_create(ctx: EventContext, integration: crate::model::Integration);
    integration_update(ctx: EventContext, integration: crate::model::Integration);
    integration_delete(ctx: EventContext, integration_id: crate::model::IntegrationId, guild_id: crate::model::GuildId, application_id: Option<crate::model::ApplicationId>);
    webhook_update(ctx: EventContext, guild_id: crate::model::GuildId, belongs_to_channel_id: crate::model::ChannelId);
    presence_update(ctx: EventContext, new_data: crate::model::Presence);
    presence_replace(ctx: EventContext, presences: Vec<crate::model::Presence>);
    typing_start(ctx: EventContext, event: crate::model::TypingStartEvent);
    user_update(ctx: EventContext, old: Option<crate::model::CurrentUser>, new: crate::model::CurrentUser);
    message_delete_bulk(ctx: EventContext, channel_id: crate::model::ChannelId, multiple_deleted_messages_ids: Vec<crate::model::MessageId>, guild_id: Option<crate::model::GuildId>);
    reaction_remove_all(ctx: EventContext, channel_id: crate::model::ChannelId, removed_from_message_id: crate::model::MessageId);
    reaction_remove_emoji(ctx: EventContext, removed_reactions: crate::model::Reaction);
    poll_vote_add(ctx: EventContext, event: crate::model::MessagePollVoteAddEvent);
    poll_vote_remove(ctx: EventContext, event: crate::model::MessagePollVoteRemoveEvent);
    command_permissions_update(ctx: EventContext, permission: crate::model::CommandPermissions);
    thread_update(ctx: EventContext, old: Option<crate::model::GuildChannel>, new: crate::model::GuildChannel);
    thread_list_sync(ctx: EventContext, thread_list_sync: crate::model::ThreadListSyncEvent);
    thread_member_update(ctx: EventContext, thread_member: crate::model::ThreadMember);
    thread_members_update(ctx: EventContext, thread_members_update: crate::model::ThreadMembersUpdateEvent);
    guild_scheduled_event_create(ctx: EventContext, event: crate::model::ScheduledEvent);
    guild_scheduled_event_update(ctx: EventContext, event: crate::model::ScheduledEvent);
    guild_scheduled_event_delete(ctx: EventContext, event: crate::model::ScheduledEvent);
    guild_scheduled_event_user_add(ctx: EventContext, subscribed: crate::model::GuildScheduledEventUserAddEvent);
    guild_scheduled_event_user_remove(ctx: EventContext, unsubscribed: crate::model::GuildScheduledEventUserRemoveEvent);
    stage_instance_create(ctx: EventContext, stage_instance: crate::model::StageInstance);
    stage_instance_update(ctx: EventContext, stage_instance: crate::model::StageInstance);
    stage_instance_delete(ctx: EventContext, stage_instance: crate::model::StageInstance);
    soundboard_sounds(ctx: EventContext, event: crate::model::SoundboardSoundsEvent);
    soundboard_sound_create(ctx: EventContext, event: crate::model::SoundboardSoundCreateEvent);
    soundboard_sound_update(ctx: EventContext, event: crate::model::SoundboardSoundUpdateEvent);
    soundboard_sounds_update(ctx: EventContext, event: crate::model::SoundboardSoundsUpdateEvent);
    soundboard_sound_delete(ctx: EventContext, event: crate::model::SoundboardSoundDeleteEvent);
    voice_server_update(ctx: EventContext, event: crate::model::VoiceServerUpdateEvent);
    voice_channel_status_update(ctx: EventContext, old: Option<String>, status: Option<String>, id: crate::model::ChannelId, guild_id: crate::model::GuildId);
    entitlement_create(ctx: EventContext, entitlement: crate::model::Entitlement);
    entitlement_update(ctx: EventContext, entitlement: crate::model::Entitlement);
    entitlement_delete(ctx: EventContext, entitlement: crate::model::Entitlement);
    interaction_create(ctx: EventContext, interaction: Interaction);
}

// ── Serenity adapter ─────────────────────────────────────────────────────────

/// Adapts our [`EventHandler`] to Serenity's internal event handler trait.
///
/// This is an internal type; users never interact with it directly.
pub(crate) struct SerenityEventAdapter<H: EventHandler> {
    pub handler: std::sync::Arc<H>,
    pub state: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<crate::client::BotState>>>,
}

// Manual impl: the handler sits behind an `Arc`, so cloning the adapter
// never requires `H: Clone` (a derived impl would add that bound).
impl<H: EventHandler> Clone for SerenityEventAdapter<H> {
    fn clone(&self) -> Self {
        Self {
            handler: self.handler.clone(),
            state: self.state.clone(),
        }
    }
}

#[async_trait]
impl<H: EventHandler> serenity::client::RawEventHandler for SerenityEventAdapter<H> {
    async fn raw_event(&self, ctx: serenity::client::Context, event: crate::model::GatewayEvent) {
        if let Some(state) = self.state.get() {
            state.events.dispatch(&event);
        }
        self.handler.raw_event(ctx, event).await;
    }
}

#[async_trait]
impl<H: EventHandler> serenity::client::EventHandler for SerenityEventAdapter<H> {
    async fn ready(&self, ctx: serenity::client::Context, ready: Ready) {
        self.handler.ready(ctx, ready).await;
    }

    async fn message(&self, ctx: serenity::client::Context, msg: Message) {
        if let Some(state) = self.state.get() {
            state.messages.dispatch(&msg);
        }
        self.handler.message(ctx, msg).await;
    }

    async fn message_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<Message>,
        new: Option<Message>,
        event: MessageUpdateEvent,
    ) {
        self.handler.message_update(ctx, old, new, event).await;
    }

    async fn message_delete(
        &self,
        ctx: serenity::client::Context,
        channel_id: ChannelId,
        message_id: MessageId,
        guild_id: Option<GuildId>,
    ) {
        self.handler
            .message_delete(ctx, channel_id, message_id, guild_id)
            .await;
    }

    async fn reaction_add(&self, ctx: EventContext, reaction: Reaction) {
        if let Some(state) = self.state.get() {
            state.reactions.dispatch(&reaction);
        }
        self.handler.reaction_add(ctx, reaction).await;
    }

    async fn reaction_remove(&self, ctx: EventContext, reaction: Reaction) {
        self.handler.reaction_remove(ctx, reaction).await;
    }

    async fn guild_create(
        &self,
        ctx: serenity::client::Context,
        guild: Guild,
        is_new: Option<bool>,
    ) {
        self.handler.guild_create(ctx, guild, is_new).await;
    }

    async fn guild_delete(
        &self,
        ctx: serenity::client::Context,
        incomplete: serenity::model::guild::UnavailableGuild,
        full: Option<Guild>,
    ) {
        self.handler.guild_delete(ctx, incomplete, full).await;
    }

    async fn guild_member_addition(&self, ctx: serenity::client::Context, member: Member) {
        self.handler.guild_member_addition(ctx, member).await;
    }

    async fn guild_member_removal(
        &self,
        ctx: serenity::client::Context,
        guild_id: GuildId,
        user: User,
        member_data: Option<Member>,
    ) {
        self.handler
            .guild_member_removal(ctx, guild_id, user, member_data)
            .await;
    }

    async fn guild_member_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<Member>,
        new: Option<Member>,
        event: GuildMemberUpdateEvent,
    ) {
        self.handler.guild_member_update(ctx, old, new, event).await;
    }

    async fn guild_role_create(&self, ctx: serenity::client::Context, new: Role) {
        self.handler.guild_role_create(ctx, new).await;
    }

    async fn guild_role_delete(
        &self,
        ctx: serenity::client::Context,
        guild_id: GuildId,
        removed_role_id: RoleId,
        removed_role: Option<Role>,
    ) {
        self.handler
            .guild_role_delete(ctx, guild_id, removed_role_id, removed_role)
            .await;
    }

    async fn invite_create(&self, ctx: serenity::client::Context, invite: InviteCreateEvent) {
        self.handler.invite_create(ctx, invite).await;
    }

    async fn invite_delete(&self, ctx: serenity::client::Context, invite: InviteDeleteEvent) {
        self.handler.invite_delete(ctx, invite).await;
    }

    async fn thread_create(&self, ctx: serenity::client::Context, thread: GuildChannel) {
        self.handler.thread_create(ctx, thread).await;
    }

    async fn thread_delete(
        &self,
        ctx: serenity::client::Context,
        thread: PartialGuildChannel,
        full_thread: Option<GuildChannel>,
    ) {
        self.handler.thread_delete(ctx, thread, full_thread).await;
    }

    async fn voice_state_update(
        &self,
        ctx: EventContext,
        old: Option<crate::model::VoiceState>,
        new: crate::model::VoiceState,
    ) {
        self.handler.voice_state_update(ctx, old, new).await;
    }

    async fn auto_moderation_rule_create(
        &self,
        ctx: EventContext,
        rule: crate::model::AutoModRule,
    ) {
        self.handler.auto_moderation_rule_create(ctx, rule).await;
    }

    async fn auto_moderation_rule_update(
        &self,
        ctx: EventContext,
        rule: crate::model::AutoModRule,
    ) {
        self.handler.auto_moderation_rule_update(ctx, rule).await;
    }

    async fn auto_moderation_rule_delete(
        &self,
        ctx: EventContext,
        rule: crate::model::AutoModRule,
    ) {
        self.handler.auto_moderation_rule_delete(ctx, rule).await;
    }

    async fn auto_moderation_action_execution(
        &self,
        ctx: EventContext,
        execution: crate::model::AutoModActionExecution,
    ) {
        self.handler
            .auto_moderation_action_execution(ctx, execution)
            .await;
    }

    async fn resume(&self, ctx: EventContext, event: crate::model::ResumedEvent) {
        self.handler.resume(ctx, event).await;
    }

    async fn cache_ready(&self, ctx: EventContext, guilds: Vec<crate::model::GuildId>) {
        self.handler.cache_ready(ctx, guilds).await;
    }

    async fn shards_ready(&self, ctx: EventContext, total_shards: u32) {
        self.handler.shards_ready(ctx, total_shards).await;
    }

    async fn shard_stage_update(
        &self,
        ctx: EventContext,
        event: crate::model::ShardStageUpdateEvent,
    ) {
        self.handler.shard_stage_update(ctx, event).await;
    }

    async fn channel_create(&self, ctx: EventContext, channel: crate::model::GuildChannel) {
        self.handler.channel_create(ctx, channel).await;
    }

    async fn category_create(&self, ctx: EventContext, category: crate::model::GuildChannel) {
        self.handler.category_create(ctx, category).await;
    }

    async fn category_delete(&self, ctx: EventContext, category: crate::model::GuildChannel) {
        self.handler.category_delete(ctx, category).await;
    }

    async fn channel_delete(
        &self,
        ctx: EventContext,
        channel: crate::model::GuildChannel,
        messages: Option<Vec<crate::model::Message>>,
    ) {
        self.handler.channel_delete(ctx, channel, messages).await;
    }

    async fn channel_update(
        &self,
        ctx: EventContext,
        old: Option<crate::model::GuildChannel>,
        new: crate::model::GuildChannel,
    ) {
        self.handler.channel_update(ctx, old, new).await;
    }

    async fn channel_pins_update(
        &self,
        ctx: EventContext,
        pin: crate::model::ChannelPinsUpdateEvent,
    ) {
        self.handler.channel_pins_update(ctx, pin).await;
    }

    async fn guild_update(
        &self,
        ctx: EventContext,
        old: Option<crate::model::Guild>,
        new: crate::model::PartialGuild,
    ) {
        self.handler.guild_update(ctx, old, new).await;
    }

    async fn guild_ban_addition(
        &self,
        ctx: EventContext,
        guild_id: crate::model::GuildId,
        banned_user: crate::model::User,
    ) {
        self.handler
            .guild_ban_addition(ctx, guild_id, banned_user)
            .await;
    }

    async fn guild_ban_removal(
        &self,
        ctx: EventContext,
        guild_id: crate::model::GuildId,
        unbanned_user: crate::model::User,
    ) {
        self.handler
            .guild_ban_removal(ctx, guild_id, unbanned_user)
            .await;
    }

    async fn guild_emojis_update(
        &self,
        ctx: EventContext,
        guild_id: crate::model::GuildId,
        current_state: std::collections::HashMap<crate::model::EmojiId, crate::model::Emoji>,
    ) {
        self.handler
            .guild_emojis_update(ctx, guild_id, current_state)
            .await;
    }

    async fn guild_stickers_update(
        &self,
        ctx: EventContext,
        guild_id: crate::model::GuildId,
        current_state: std::collections::HashMap<crate::model::StickerId, crate::model::Sticker>,
    ) {
        self.handler
            .guild_stickers_update(ctx, guild_id, current_state)
            .await;
    }

    async fn guild_integrations_update(&self, ctx: EventContext, guild_id: crate::model::GuildId) {
        self.handler.guild_integrations_update(ctx, guild_id).await;
    }

    async fn guild_members_chunk(
        &self,
        ctx: EventContext,
        chunk: crate::model::GuildMembersChunkEvent,
    ) {
        self.handler.guild_members_chunk(ctx, chunk).await;
    }

    async fn guild_role_update(
        &self,
        ctx: EventContext,
        old: Option<crate::model::Role>,
        new: crate::model::Role,
    ) {
        self.handler.guild_role_update(ctx, old, new).await;
    }

    async fn guild_audit_log_entry_create(
        &self,
        ctx: EventContext,
        entry: crate::model::AuditLogEntry,
        guild_id: crate::model::GuildId,
    ) {
        self.handler
            .guild_audit_log_entry_create(ctx, entry, guild_id)
            .await;
    }

    async fn integration_create(&self, ctx: EventContext, integration: crate::model::Integration) {
        self.handler.integration_create(ctx, integration).await;
    }

    async fn integration_update(&self, ctx: EventContext, integration: crate::model::Integration) {
        self.handler.integration_update(ctx, integration).await;
    }

    async fn integration_delete(
        &self,
        ctx: EventContext,
        integration_id: crate::model::IntegrationId,
        guild_id: crate::model::GuildId,
        application_id: Option<crate::model::ApplicationId>,
    ) {
        self.handler
            .integration_delete(ctx, integration_id, guild_id, application_id)
            .await;
    }

    async fn webhook_update(
        &self,
        ctx: EventContext,
        guild_id: crate::model::GuildId,
        belongs_to_channel_id: crate::model::ChannelId,
    ) {
        self.handler
            .webhook_update(ctx, guild_id, belongs_to_channel_id)
            .await;
    }

    async fn presence_update(&self, ctx: EventContext, new_data: crate::model::Presence) {
        self.handler.presence_update(ctx, new_data).await;
    }

    async fn presence_replace(&self, ctx: EventContext, presences: Vec<crate::model::Presence>) {
        self.handler.presence_replace(ctx, presences).await;
    }

    async fn typing_start(&self, ctx: EventContext, event: crate::model::TypingStartEvent) {
        self.handler.typing_start(ctx, event).await;
    }

    async fn user_update(
        &self,
        ctx: EventContext,
        old: Option<crate::model::CurrentUser>,
        new: crate::model::CurrentUser,
    ) {
        self.handler.user_update(ctx, old, new).await;
    }

    async fn message_delete_bulk(
        &self,
        ctx: EventContext,
        channel_id: crate::model::ChannelId,
        multiple_deleted_messages_ids: Vec<crate::model::MessageId>,
        guild_id: Option<crate::model::GuildId>,
    ) {
        self.handler
            .message_delete_bulk(ctx, channel_id, multiple_deleted_messages_ids, guild_id)
            .await;
    }

    async fn reaction_remove_all(
        &self,
        ctx: EventContext,
        channel_id: crate::model::ChannelId,
        removed_from_message_id: crate::model::MessageId,
    ) {
        self.handler
            .reaction_remove_all(ctx, channel_id, removed_from_message_id)
            .await;
    }

    async fn reaction_remove_emoji(
        &self,
        ctx: EventContext,
        removed_reactions: crate::model::Reaction,
    ) {
        self.handler
            .reaction_remove_emoji(ctx, removed_reactions)
            .await;
    }

    async fn poll_vote_add(&self, ctx: EventContext, event: crate::model::MessagePollVoteAddEvent) {
        self.handler.poll_vote_add(ctx, event).await;
    }

    async fn poll_vote_remove(
        &self,
        ctx: EventContext,
        event: crate::model::MessagePollVoteRemoveEvent,
    ) {
        self.handler.poll_vote_remove(ctx, event).await;
    }

    async fn command_permissions_update(
        &self,
        ctx: EventContext,
        permission: crate::model::CommandPermissions,
    ) {
        self.handler
            .command_permissions_update(ctx, permission)
            .await;
    }

    async fn thread_update(
        &self,
        ctx: EventContext,
        old: Option<crate::model::GuildChannel>,
        new: crate::model::GuildChannel,
    ) {
        self.handler.thread_update(ctx, old, new).await;
    }

    async fn thread_list_sync(
        &self,
        ctx: EventContext,
        thread_list_sync: crate::model::ThreadListSyncEvent,
    ) {
        self.handler.thread_list_sync(ctx, thread_list_sync).await;
    }

    async fn thread_member_update(
        &self,
        ctx: EventContext,
        thread_member: crate::model::ThreadMember,
    ) {
        self.handler.thread_member_update(ctx, thread_member).await;
    }

    async fn thread_members_update(
        &self,
        ctx: EventContext,
        thread_members_update: crate::model::ThreadMembersUpdateEvent,
    ) {
        self.handler
            .thread_members_update(ctx, thread_members_update)
            .await;
    }

    async fn guild_scheduled_event_create(
        &self,
        ctx: EventContext,
        event: crate::model::ScheduledEvent,
    ) {
        self.handler.guild_scheduled_event_create(ctx, event).await;
    }

    async fn guild_scheduled_event_update(
        &self,
        ctx: EventContext,
        event: crate::model::ScheduledEvent,
    ) {
        self.handler.guild_scheduled_event_update(ctx, event).await;
    }

    async fn guild_scheduled_event_delete(
        &self,
        ctx: EventContext,
        event: crate::model::ScheduledEvent,
    ) {
        self.handler.guild_scheduled_event_delete(ctx, event).await;
    }

    async fn guild_scheduled_event_user_add(
        &self,
        ctx: EventContext,
        subscribed: crate::model::GuildScheduledEventUserAddEvent,
    ) {
        self.handler
            .guild_scheduled_event_user_add(ctx, subscribed)
            .await;
    }

    async fn guild_scheduled_event_user_remove(
        &self,
        ctx: EventContext,
        unsubscribed: crate::model::GuildScheduledEventUserRemoveEvent,
    ) {
        self.handler
            .guild_scheduled_event_user_remove(ctx, unsubscribed)
            .await;
    }

    async fn stage_instance_create(
        &self,
        ctx: EventContext,
        stage_instance: crate::model::StageInstance,
    ) {
        self.handler
            .stage_instance_create(ctx, stage_instance)
            .await;
    }

    async fn stage_instance_update(
        &self,
        ctx: EventContext,
        stage_instance: crate::model::StageInstance,
    ) {
        self.handler
            .stage_instance_update(ctx, stage_instance)
            .await;
    }

    async fn stage_instance_delete(
        &self,
        ctx: EventContext,
        stage_instance: crate::model::StageInstance,
    ) {
        self.handler
            .stage_instance_delete(ctx, stage_instance)
            .await;
    }

    async fn soundboard_sounds(
        &self,
        ctx: EventContext,
        event: crate::model::SoundboardSoundsEvent,
    ) {
        self.handler.soundboard_sounds(ctx, event).await;
    }

    async fn soundboard_sound_create(
        &self,
        ctx: EventContext,
        event: crate::model::SoundboardSoundCreateEvent,
    ) {
        self.handler.soundboard_sound_create(ctx, event).await;
    }

    async fn soundboard_sound_update(
        &self,
        ctx: EventContext,
        event: crate::model::SoundboardSoundUpdateEvent,
    ) {
        self.handler.soundboard_sound_update(ctx, event).await;
    }

    async fn soundboard_sounds_update(
        &self,
        ctx: EventContext,
        event: crate::model::SoundboardSoundsUpdateEvent,
    ) {
        self.handler.soundboard_sounds_update(ctx, event).await;
    }

    async fn soundboard_sound_delete(
        &self,
        ctx: EventContext,
        event: crate::model::SoundboardSoundDeleteEvent,
    ) {
        self.handler.soundboard_sound_delete(ctx, event).await;
    }

    async fn voice_server_update(
        &self,
        ctx: EventContext,
        event: crate::model::VoiceServerUpdateEvent,
    ) {
        self.handler.voice_server_update(ctx, event).await;
    }

    async fn voice_channel_status_update(
        &self,
        ctx: EventContext,
        old: Option<String>,
        status: Option<String>,
        id: crate::model::ChannelId,
        guild_id: crate::model::GuildId,
    ) {
        self.handler
            .voice_channel_status_update(ctx, old, status, id, guild_id)
            .await;
    }

    async fn entitlement_create(&self, ctx: EventContext, entitlement: crate::model::Entitlement) {
        self.handler.entitlement_create(ctx, entitlement).await;
    }

    async fn entitlement_update(&self, ctx: EventContext, entitlement: crate::model::Entitlement) {
        self.handler.entitlement_update(ctx, entitlement).await;
    }

    async fn entitlement_delete(&self, ctx: EventContext, entitlement: crate::model::Entitlement) {
        self.handler.entitlement_delete(ctx, entitlement).await;
    }

    async fn interaction_create(&self, ctx: serenity::client::Context, interaction: Interaction) {
        self.handler.interaction_create(ctx, interaction).await;
    }
}

#[cfg(test)]
mod tests {
    use crate::model::VoiceState;
    use serenity::json::{from_value, json};

    fn state(channel: Option<&str>) -> VoiceState {
        from_value(json!({
            "guild_id":"1", "channel_id":channel, "user_id":"2",
            "session_id":"fixture", "deaf":false, "mute":false,
            "self_deaf":false, "self_mute":false, "self_video":false,
            "suppress":false
        }))
        .unwrap()
    }

    #[test]
    fn voice_join_move_leave_and_mute_keep_identity_without_member_cache() {
        let joined = state(Some("10"));
        let moved = state(Some("20"));
        let left = state(None);
        for state in [&joined, &moved, &left] {
            assert_eq!(state.guild_id.unwrap().get(), 1);
            assert_eq!(state.user_id.get(), 2);
            assert!(state.member.is_none());
        }
        assert_eq!(joined.channel_id.unwrap().get(), 10);
        assert_eq!(moved.channel_id.unwrap().get(), 20);
        assert!(left.channel_id.is_none());
        let mut muted = moved.clone();
        muted.mute = true;
        muted.self_deaf = true;
        assert_eq!(muted.channel_id, moved.channel_id);
        assert!(muted.mute && muted.self_deaf);
        assert!(!moved.mute && !moved.self_deaf);
    }
}
