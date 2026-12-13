//! Extra guild/channel helpers on [`Context`]: audit log, invites,
//! pins, typing, stage instances, soundboard, forum posts, bulk ban
//! and member prune.
//!
//! Same contract as the moderation (Phần 11) and guild administration
//! helpers: guild-only where Discord requires a guild, no invoker
//! authorization (commands must check their caller), HTTP 403 mapped
//! to [`CheckError::BotMissingPermission`], and framework-owned
//! option types — no serenity builder in a public signature.

use std::sync::Arc;

use serenity::builder::{
    CreateAttachment, CreateForumPost, CreateInvite, CreateMessage, CreateSoundboard,
    CreateStageInstance, EditSoundboard, EditStageInstance,
};

use crate::error::{ApiError, CheckError, Error, Result};
use crate::model::{
    AuditLogAction, AuditLogEntry, AuditLogEntryId, BulkBanResponse, ChannelId, EmojiId,
    ForumTagId, GuildChannel, GuildId, Invite, Message, MessageId, RichInvite, SoundId, Soundboard,
    StageInstance, Typing, UserId,
};

use super::context::Context;

// ── Shared helpers ───────────────────────────────────────────────────────────

fn extras_guild(ctx: &Context) -> Result<GuildId> {
    ctx.guild_id()
        .ok_or_else(|| Error::other("this helper requires a guild context"))
}

/// Map a serenity error like the moderation/guild-admin helpers do:
/// HTTP 403 becomes `BotMissingPermission`, anything else is kept.
fn extras_error(error: serenity::Error, permission: &str) -> Error {
    let status = match &error {
        serenity::Error::Http(http) => http.status_code().map(|s| s.as_u16()),
        _ => None,
    };
    if status == Some(403) {
        CheckError::BotMissingPermission {
            permission: format!("{permission} (Discord returned HTTP 403)"),
        }
        .into()
    } else {
        Error::Api(Arc::new(ApiError(error)))
    }
}

fn validate_name(kind: &str, name: &str) -> Result<()> {
    let len = name.chars().count();
    if len == 0 || len > 100 {
        return Err(Error::other(format!(
            "{kind} name must be 1..=100 characters, got {len}"
        )));
    }
    Ok(())
}

// ── Audit log ────────────────────────────────────────────────────────────────

/// Filters for [`Context::audit_logs`]. All fields are optional;
/// Discord returns the newest entries first.
#[derive(Debug, Clone, Default)]
pub struct AuditLogQuery {
    limit: Option<u8>,
    user_id: Option<UserId>,
    action: Option<AuditLogAction>,
    before: Option<AuditLogEntryId>,
}

impl AuditLogQuery {
    /// Create an audit-log query using Discord's default filters.
    pub fn new() -> Self {
        Self::default()
    }

    /// Maximum entries to return (1–100; Discord's default is 50).
    pub fn limit(mut self, limit: u8) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Only entries performed by this user.
    pub fn user(mut self, user_id: UserId) -> Self {
        self.user_id = Some(user_id);
        self
    }

    /// Only entries of this action type.
    pub fn action(mut self, action: AuditLogAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Only entries older than this entry (pagination cursor).
    pub fn before(mut self, entry_id: AuditLogEntryId) -> Self {
        self.before = Some(entry_id);
        self
    }

    fn validate(&self) -> Result<()> {
        if let Some(limit) = self.limit {
            if limit == 0 || limit > 100 {
                return Err(Error::other(format!(
                    "audit log limit must be 1..=100, got {limit}"
                )));
            }
        }
        Ok(())
    }
}

// ── Invites ──────────────────────────────────────────────────────────────────

/// Options for [`Context::create_invite`].
#[derive(Debug, Clone, Default)]
pub struct InviteOptions {
    max_age_seconds: Option<u32>,
    max_uses: Option<u8>,
    temporary: bool,
}

impl InviteOptions {
    /// Create an invite using Discord's default expiry and membership settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Seconds until the invite expires (0 = never).
    pub fn max_age_seconds(mut self, seconds: u32) -> Self {
        self.max_age_seconds = Some(seconds);
        self
    }

    /// Maximum number of uses (0 = unlimited).
    pub fn max_uses(mut self, uses: u8) -> Self {
        self.max_uses = Some(uses);
        self
    }

    /// Temporary membership: users are kicked when they disconnect
    /// unless they got a role meanwhile.
    pub fn temporary(mut self, temporary: bool) -> Self {
        self.temporary = temporary;
        self
    }

    fn build(self) -> CreateInvite<'static> {
        let mut builder = CreateInvite::new();
        if let Some(age) = self.max_age_seconds {
            builder = builder.max_age(age);
        }
        if let Some(uses) = self.max_uses {
            builder = builder.max_uses(uses);
        }
        builder = builder.temporary(self.temporary);
        builder
    }
}

// ── Soundboard ───────────────────────────────────────────────────────────────

/// Options shared by soundboard sound creation.
#[derive(Debug, Clone, Default)]
pub struct SoundboardOptions {
    volume: Option<f64>,
    emoji_name: Option<String>,
    emoji_id: Option<EmojiId>,
}

impl SoundboardOptions {
    /// Create soundboard options using Discord's default volume and emoji.
    pub fn new() -> Self {
        Self::default()
    }

    /// Playback volume, 0.0–1.0.
    pub fn volume(mut self, volume: f64) -> Self {
        self.volume = Some(volume);
        self
    }

    /// A unicode emoji associated with the sound.
    pub fn emoji_name(mut self, name: impl Into<String>) -> Self {
        self.emoji_name = Some(name.into());
        self
    }

    /// A custom emoji associated with the sound.
    pub fn emoji_id(mut self, emoji_id: EmojiId) -> Self {
        self.emoji_id = Some(emoji_id);
        self
    }

    fn validate(&self) -> Result<()> {
        validate_volume(self.volume)
    }
}

/// Options for editing a soundboard sound.
#[derive(Debug, Clone, Default)]
pub struct EditSoundboardOptions {
    name: Option<String>,
    volume: Option<f64>,
    emoji_name: Option<String>,
    emoji_id: Option<EmojiId>,
}

impl EditSoundboardOptions {
    /// Create an edit that leaves every soundboard property unchanged.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the replacement sound name, containing 1–100 characters.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Set playback volume in the inclusive range 0.0–1.0.
    pub fn volume(mut self, volume: f64) -> Self {
        self.volume = Some(volume);
        self
    }

    /// Set the Unicode emoji associated with the sound.
    pub fn emoji_name(mut self, name: impl Into<String>) -> Self {
        self.emoji_name = Some(name.into());
        self
    }

    /// Set the custom emoji ID associated with the sound.
    pub fn emoji_id(mut self, emoji_id: EmojiId) -> Self {
        self.emoji_id = Some(emoji_id);
        self
    }

    fn validate(&self) -> Result<()> {
        if let Some(name) = &self.name {
            validate_name("soundboard sound", name)?;
        }
        validate_volume(self.volume)
    }

    fn build(self) -> EditSoundboard<'static> {
        let mut builder = EditSoundboard::new();
        if let Some(name) = self.name {
            builder = builder.name(name);
        }
        if let Some(volume) = self.volume {
            builder = builder.volume(volume);
        }
        if let Some(emoji) = self.emoji_name {
            builder = builder.emoji_name(emoji);
        }
        if let Some(emoji) = self.emoji_id {
            builder = builder.emoji_id(emoji);
        }
        builder
    }
}

fn validate_volume(volume: Option<f64>) -> Result<()> {
    if let Some(volume) = volume {
        if !(0.0..=1.0).contains(&volume) {
            return Err(Error::other(format!(
                "soundboard volume must be 0.0..=1.0, got {volume}"
            )));
        }
    }
    Ok(())
}

// ── Forum posts ──────────────────────────────────────────────────────────────

/// Options for [`Context::create_forum_post`]: the thread title and
/// the content of its first message.
#[derive(Debug, Clone)]
pub struct ForumPostOptions {
    name: String,
    content: String,
    applied_tags: Vec<ForumTagId>,
    slowmode_seconds: Option<u16>,
}

impl ForumPostOptions {
    /// Create forum-post options with a title and initial message content.
    pub fn new(name: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            content: content.into(),
            applied_tags: Vec::new(),
            slowmode_seconds: None,
        }
    }

    /// Apply a forum tag to the new post.
    pub fn add_tag(mut self, tag_id: ForumTagId) -> Self {
        self.applied_tags.push(tag_id);
        self
    }

    /// Slowmode for the new thread, in seconds.
    pub fn slowmode_seconds(mut self, seconds: u16) -> Self {
        self.slowmode_seconds = Some(seconds);
        self
    }

    fn validate(&self) -> Result<()> {
        validate_name("forum post", &self.name)?;
        let len = self.content.chars().count();
        if len == 0 || len > 2000 {
            return Err(Error::other(format!(
                "forum post content must be 1..=2000 characters, got {len}"
            )));
        }
        Ok(())
    }

    fn build(self) -> CreateForumPost<'static> {
        let message = CreateMessage::new().content(self.content);
        let mut builder = CreateForumPost::new(self.name, message);
        if !self.applied_tags.is_empty() {
            builder = builder.set_applied_tags(self.applied_tags);
        }
        if let Some(seconds) = self.slowmode_seconds {
            builder = builder.rate_limit_per_user(seconds);
        }
        builder
    }
}

// ── Bulk moderation validation ───────────────────────────────────────────────

fn validate_bulk_ban(user_count: usize, delete_message_seconds: u32) -> Result<()> {
    if user_count == 0 || user_count > 200 {
        return Err(Error::other(format!(
            "bulk ban needs 1..=200 user ids, got {user_count}"
        )));
    }
    if delete_message_seconds > 604_800 {
        return Err(Error::other(format!(
            "delete_message_seconds must be <= 604800 (7 days), got {delete_message_seconds}"
        )));
    }
    Ok(())
}

fn validate_prune_days(days: u8) -> Result<()> {
    if days == 0 || days > 30 {
        return Err(Error::other(format!(
            "prune days must be 1..=30, got {days}"
        )));
    }
    Ok(())
}

// ── Context helpers ──────────────────────────────────────────────────────────

impl Context {
    fn extras_cache_http(&self) -> (&Arc<serenity::cache::Cache>, &serenity::http::Http) {
        (&self.cache, &self.http)
    }

    // ── Audit log ──

    /// Read the guild's audit log (newest first). Requires the bot's
    /// VIEW_AUDIT_LOG permission.
    pub async fn audit_logs(&self, query: AuditLogQuery) -> Result<Vec<AuditLogEntry>> {
        let guild = extras_guild(self)?;
        query.validate()?;
        let logs = guild
            .audit_logs(
                &*self.http,
                query.action,
                query.user_id,
                query.before,
                query.limit,
            )
            .await
            .map_err(|e| extras_error(e, "VIEW_AUDIT_LOG"))?;
        Ok(logs.entries)
    }

    // ── Invites ──

    /// All invites of the guild. Requires MANAGE_GUILD.
    pub async fn guild_invites(&self) -> Result<Vec<RichInvite>> {
        let guild = extras_guild(self)?;
        guild
            .invites(&*self.http)
            .await
            .map_err(|e| extras_error(e, "MANAGE_GUILD"))
    }

    /// All invites of the invocation's channel. Requires
    /// MANAGE_CHANNELS.
    pub async fn channel_invites(&self) -> Result<Vec<RichInvite>> {
        self.channel_id()
            .invites(&*self.http)
            .await
            .map_err(|e| extras_error(e, "MANAGE_CHANNELS"))
    }

    /// Create an invite for the invocation's channel. Requires
    /// CREATE_INSTANT_INVITE.
    pub async fn create_invite(&self, options: InviteOptions) -> Result<RichInvite> {
        self.channel_id()
            .create_invite(self.extras_cache_http(), options.build())
            .await
            .map_err(|e| extras_error(e, "CREATE_INSTANT_INVITE"))
    }

    /// Delete an invite by its code. Requires MANAGE_GUILD.
    pub async fn delete_invite(&self, code: &str) -> Result<Invite> {
        self.http
            .delete_invite(code, None)
            .await
            .map_err(|e| extras_error(e, "MANAGE_GUILD"))
    }

    // ── Pins & typing ──

    /// The pinned messages of the invocation's channel.
    pub async fn pins(&self) -> Result<Vec<Message>> {
        self.channel_id()
            .pins(&*self.http)
            .await
            .map_err(|e| extras_error(e, "READ_MESSAGE_HISTORY"))
    }

    /// Pin a message in the invocation's channel. Requires
    /// MANAGE_MESSAGES.
    pub async fn pin_message(&self, message_id: MessageId) -> Result<()> {
        self.channel_id()
            .pin(&*self.http, message_id)
            .await
            .map_err(|e| extras_error(e, "MANAGE_MESSAGES"))
    }

    /// Unpin a message in the invocation's channel. Requires
    /// MANAGE_MESSAGES.
    pub async fn unpin_message(&self, message_id: MessageId) -> Result<()> {
        self.channel_id()
            .unpin(&*self.http, message_id)
            .await
            .map_err(|e| extras_error(e, "MANAGE_MESSAGES"))
    }

    /// Show "typing…" in the invocation's channel once.
    pub async fn trigger_typing(&self) -> Result<()> {
        self.channel_id()
            .broadcast_typing(&*self.http)
            .await
            .map_err(|e| extras_error(e, "SEND_MESSAGES"))
    }

    /// Keep "typing…" alive in the invocation's channel until the
    /// returned guard is stopped or dropped (serenity re-sends it
    /// periodically on a background task).
    pub fn start_typing(&self) -> Typing {
        self.channel_id().start_typing(&self.http)
    }

    // ── Stage instances ──

    /// Start a stage instance in a stage channel. Requires
    /// MANAGE_CHANNELS (and stage moderator rights on Discord's
    /// side).
    pub async fn create_stage_instance(
        &self,
        channel_id: ChannelId,
        topic: &str,
        send_notification: bool,
    ) -> Result<StageInstance> {
        let len = topic.chars().count();
        if len == 0 || len > 120 {
            return Err(Error::other(format!(
                "stage topic must be 1..=120 characters, got {len}"
            )));
        }
        let builder = CreateStageInstance::new(topic).send_start_notification(send_notification);
        channel_id
            .create_stage_instance(self.extras_cache_http(), builder)
            .await
            .map_err(|e| extras_error(e, "MANAGE_CHANNELS"))
    }

    /// The live stage instance of a stage channel, if any.
    pub async fn stage_instance(&self, channel_id: ChannelId) -> Result<StageInstance> {
        channel_id
            .get_stage_instance(&*self.http)
            .await
            .map_err(|e| extras_error(e, "MANAGE_CHANNELS"))
    }

    /// Change the topic of a live stage instance.
    pub async fn edit_stage_instance(
        &self,
        channel_id: ChannelId,
        topic: &str,
    ) -> Result<StageInstance> {
        let builder = EditStageInstance::new().topic(topic);
        channel_id
            .edit_stage_instance(self.extras_cache_http(), builder)
            .await
            .map_err(|e| extras_error(e, "MANAGE_CHANNELS"))
    }

    /// End a stage instance.
    pub async fn delete_stage_instance(&self, channel_id: ChannelId) -> Result<()> {
        channel_id
            .delete_stage_instance(&*self.http)
            .await
            .map_err(|e| extras_error(e, "MANAGE_CHANNELS"))
    }

    // ── Soundboard ──

    /// Create a guild soundboard sound from raw audio bytes (MP3 or
    /// OGG; uploaded as `sound.mp3`). Requires MANAGE_GUILD.
    pub async fn create_soundboard_sound(
        &self,
        name: &str,
        audio: &[u8],
        options: SoundboardOptions,
    ) -> Result<Soundboard> {
        let guild = extras_guild(self)?;
        validate_name("soundboard sound", name)?;
        options.validate()?;
        let attachment = CreateAttachment::bytes(audio.to_vec(), "sound.mp3");
        let mut builder = CreateSoundboard::new(name, &attachment);
        if let Some(volume) = options.volume {
            builder = builder.volume(volume);
        }
        if let Some(emoji) = options.emoji_name {
            builder = builder.emoji_name(emoji);
        }
        if let Some(emoji) = options.emoji_id {
            builder = builder.emoji_id(emoji);
        }
        self.http
            .create_guild_soundboard(guild, &builder, None)
            .await
            .map_err(|e| extras_error(e, "MANAGE_GUILD"))
    }

    /// All soundboard sounds of the guild.
    pub async fn soundboard_sounds(&self) -> Result<Vec<Soundboard>> {
        let guild = extras_guild(self)?;
        self.http
            .get_guild_soundboards(guild)
            .await
            .map_err(|e| extras_error(e, "MANAGE_GUILD"))
    }

    /// Edit a soundboard sound. Requires MANAGE_GUILD.
    pub async fn edit_soundboard_sound(
        &self,
        sound_id: SoundId,
        options: EditSoundboardOptions,
    ) -> Result<Soundboard> {
        let guild = extras_guild(self)?;
        options.validate()?;
        self.http
            .edit_guild_soundboard(guild, sound_id, &options.build(), None)
            .await
            .map_err(|e| extras_error(e, "MANAGE_GUILD"))
    }

    /// Delete a soundboard sound. Requires MANAGE_GUILD.
    pub async fn delete_soundboard_sound(&self, sound_id: SoundId) -> Result<()> {
        let guild = extras_guild(self)?;
        self.http
            .delete_guild_soundboard(guild, sound_id, None)
            .await
            .map_err(|e| extras_error(e, "MANAGE_GUILD"))
    }

    /// Play a soundboard sound in a voice channel. `source_guild_id`
    /// is the guild the sound belongs to (`None` for the current
    /// guild's sounds or Discord's default sounds).
    pub async fn send_soundboard_sound(
        &self,
        voice_channel_id: ChannelId,
        sound_id: SoundId,
        source_guild_id: Option<GuildId>,
    ) -> Result<()> {
        let mut body = serde_json::json!({ "sound_id": sound_id });
        if let Some(guild) = source_guild_id {
            body["source_guild_id"] = serde_json::json!(guild);
        }
        self.http
            .send_soundboard_sound(voice_channel_id, &body)
            .await
            .map_err(|e| extras_error(e, "SEND_SOUNDBOARD"))
    }

    // ── Forum posts ──

    /// Create a post (thread) in a forum channel. Requires
    /// SEND_MESSAGES in the forum parent (CREATE_PUBLIC_THREADS is ignored by
    /// Discord for forum posts). Tags must exist in that forum; moderated tags
    /// may require MANAGE_THREADS. Commands must authorize their invoker too.
    pub async fn create_forum_post(
        &self,
        forum_channel_id: ChannelId,
        options: ForumPostOptions,
    ) -> Result<GuildChannel> {
        options.validate()?;
        forum_channel_id
            .create_forum_post(self.extras_cache_http(), options.build())
            .await
            .map_err(|e| {
                extras_error(
                    e,
                    "SEND_MESSAGES in the forum; check tags and channel access",
                )
            })
    }

    // ── Bulk ban & prune ──

    /// Ban up to 200 users at once, optionally deleting their
    /// messages from the last `delete_message_seconds` seconds.
    /// Returns which users were banned and which failed. Requires
    /// BAN_MEMBERS.
    pub async fn bulk_ban(
        &self,
        user_ids: &[UserId],
        delete_message_seconds: u32,
    ) -> Result<BulkBanResponse> {
        let guild = extras_guild(self)?;
        validate_bulk_ban(user_ids.len(), delete_message_seconds)?;
        let body = serde_json::json!({
            "user_ids": user_ids,
            "delete_message_seconds": delete_message_seconds,
        });
        self.http
            .bulk_ban_users(guild, &body, None)
            .await
            .map_err(|e| extras_error(e, "BAN_MEMBERS"))
    }

    /// How many members a prune with this inactivity window would
    /// remove, without removing anyone. Requires KICK_MEMBERS.
    pub async fn prune_count(&self, days: u8) -> Result<u32> {
        let guild = extras_guild(self)?;
        validate_prune_days(days)?;
        let prune = guild
            .prune_count(&*self.http, days)
            .await
            .map_err(|e| extras_error(e, "KICK_MEMBERS"))?;
        Ok(prune.pruned as u32)
    }

    /// Prune members inactive for `days` days (they also must have
    /// no roles). Returns how many were removed. Requires
    /// KICK_MEMBERS.
    pub async fn prune(&self, days: u8) -> Result<u32> {
        let guild = extras_guild(self)?;
        validate_prune_days(days)?;
        let prune = guild
            .start_prune(&*self.http, days)
            .await
            .map_err(|e| extras_error(e, "KICK_MEMBERS"))?;
        Ok(prune.pruned as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_query_validation() {
        assert!(AuditLogQuery::new().validate().is_ok());
        assert!(AuditLogQuery::new().limit(100).validate().is_ok());
        assert!(AuditLogQuery::new().limit(0).validate().is_err());
        assert!(AuditLogQuery::new().limit(101).validate().is_err());
    }

    #[test]
    fn soundboard_volume_validation() {
        assert!(SoundboardOptions::new().validate().is_ok());
        assert!(SoundboardOptions::new().volume(1.0).validate().is_ok());
        assert!(SoundboardOptions::new().volume(1.5).validate().is_err());
        assert!(SoundboardOptions::new().volume(-0.1).validate().is_err());
        assert!(EditSoundboardOptions::new()
            .name("x".repeat(101))
            .validate()
            .is_err());
    }

    #[test]
    fn forum_post_validation() {
        assert!(ForumPostOptions::new("Title", "Body").validate().is_ok());
        assert!(ForumPostOptions::new("", "Body").validate().is_err());
        assert!(ForumPostOptions::new("Title", "").validate().is_err());
        assert!(ForumPostOptions::new("Title", "x".repeat(2001))
            .validate()
            .is_err());
    }

    #[test]
    fn forum_post_preserves_tags_and_initial_message() {
        let payload = serde_json::to_value(
            ForumPostOptions::new("Title", "Body")
                .add_tag(ForumTagId::new(42))
                .slowmode_seconds(10)
                .build(),
        )
        .unwrap();
        assert_eq!(payload["applied_tags"], serde_json::json!(["42"]));
        assert_eq!(payload["message"]["content"], "Body");
        assert_eq!(payload["rate_limit_per_user"], 10);
    }

    #[test]
    fn bulk_ban_and_prune_validation() {
        assert!(validate_bulk_ban(1, 0).is_ok());
        assert!(validate_bulk_ban(200, 604_800).is_ok());
        assert!(validate_bulk_ban(0, 0).is_err());
        assert!(validate_bulk_ban(201, 0).is_err());
        assert!(validate_bulk_ban(1, 604_801).is_err());
        assert!(validate_prune_days(30).is_ok());
        assert!(validate_prune_days(0).is_err());
        assert!(validate_prune_days(31).is_err());
    }
}
