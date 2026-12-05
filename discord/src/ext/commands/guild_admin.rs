//! Guild administration helpers on [`Context`]: roles, channels,
//! categories and AutoMod rules.
//!
//! These follow the same contract as the moderation helpers
//! (Phần 11): they only work in a guild, they never authorize the
//! invoker (commands must check their caller), and an HTTP 403 from
//! Discord is mapped to [`CheckError::BotMissingPermission`] naming
//! the permission the *bot* lacks. All option types are the
//! framework's own — no serenity builder appears in a public
//! signature — while return types are the models the framework
//! already re-exports.

use std::sync::Arc;
use std::time::Duration;

use serenity::builder::{CreateChannel, EditAutoModRule, EditChannel, EditRole};
use serenity::model::channel::{PermissionOverwrite, PermissionOverwriteType};
use serenity::model::guild::automod::{Action, EventType, KeywordPresetType, Trigger};

use crate::error::{ApiError, CheckError, Error, Result};
use crate::model::{
    AutoModRule, ChannelId, Color, GuildChannel, GuildId, Permissions, Role, RoleId, RuleId, UserId,
};

use super::context::Context;

// ── Shared helpers ───────────────────────────────────────────────────────────

fn admin_guild(ctx: &Context) -> Result<GuildId> {
    ctx.guild_id()
        .ok_or_else(|| Error::other("guild administration helpers require a guild context"))
}

/// Map a serenity error like `moderation_error` does in context.rs:
/// HTTP 403 becomes `BotMissingPermission`, anything else is kept.
fn admin_error(error: serenity::Error, permission: &str) -> Error {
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

// ── Roles ────────────────────────────────────────────────────────────────────

/// Options for creating or editing a role. Every field is optional;
/// `create_role` additionally requires `name` to be set.
#[derive(Clone, Debug, Default)]
pub struct RoleOptions {
    /// Role name; required when creating a role and otherwise left unchanged when absent.
    pub name: Option<String>,
    /// Display color to assign to the role.
    pub color: Option<Color>,
    /// Guild permissions granted by the role.
    pub permissions: Option<Permissions>,
    /// Whether members with this role appear separately in the member list.
    pub hoist: Option<bool>,
    /// Whether everyone may mention this role.
    pub mentionable: Option<bool>,
}

impl RoleOptions {
    /// Create options that leave all role properties unspecified.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the role name, which must contain 1–100 characters.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Set the role's display color.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Set the permissions granted by the role.
    pub fn permissions(mut self, permissions: Permissions) -> Self {
        self.permissions = Some(permissions);
        self
    }

    /// Choose whether to display role members separately.
    pub fn hoist(mut self, hoist: bool) -> Self {
        self.hoist = Some(hoist);
        self
    }

    /// Choose whether everyone may mention the role.
    pub fn mentionable(mut self, mentionable: bool) -> Self {
        self.mentionable = Some(mentionable);
        self
    }

    fn validate(&self, require_name: bool) -> Result<()> {
        match &self.name {
            Some(name) => validate_name("role", name),
            None if require_name => Err(Error::other("role name is required when creating a role")),
            None => Ok(()),
        }
    }

    fn build(&self) -> EditRole<'_> {
        let mut builder = EditRole::new();
        if let Some(name) = &self.name {
            builder = builder.name(name.clone());
        }
        if let Some(color) = self.color {
            builder = builder.colour(serenity::model::Colour::from(color.0));
        }
        if let Some(permissions) = self.permissions {
            builder = builder.permissions(permissions);
        }
        if let Some(hoist) = self.hoist {
            builder = builder.hoist(hoist);
        }
        if let Some(mentionable) = self.mentionable {
            builder = builder.mentionable(mentionable);
        }
        builder
    }
}

// ── Channels & categories ────────────────────────────────────────────────────

/// Who a [`ChannelOverwrite`] applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverwriteTarget {
    /// Apply the overwrite to every member holding this role.
    Role(RoleId),
    /// Apply the overwrite to one member.
    Member(UserId),
}

/// One permission overwrite for a channel: `allow` wins over `deny`
/// for the bits set in each, following Discord's overwrite rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelOverwrite {
    /// Role or member affected by this overwrite.
    pub target: OverwriteTarget,
    /// Permission bits explicitly granted by this overwrite.
    pub allow: Permissions,
    /// Permission bits explicitly denied by this overwrite.
    pub deny: Permissions,
}

impl ChannelOverwrite {
    /// Create a permission overwrite for a role.
    pub fn role(role_id: RoleId, allow: Permissions, deny: Permissions) -> Self {
        Self {
            target: OverwriteTarget::Role(role_id),
            allow,
            deny,
        }
    }

    /// Create a permission overwrite for an individual member.
    pub fn member(user_id: UserId, allow: Permissions, deny: Permissions) -> Self {
        Self {
            target: OverwriteTarget::Member(user_id),
            allow,
            deny,
        }
    }

    fn to_serenity(self) -> PermissionOverwrite {
        let kind = match self.target {
            OverwriteTarget::Role(id) => PermissionOverwriteType::Role(id),
            OverwriteTarget::Member(id) => PermissionOverwriteType::Member(id),
        };
        PermissionOverwrite {
            allow: self.allow,
            deny: self.deny,
            kind,
        }
    }
}

/// Options for creating a text/voice channel or a category.
#[derive(Clone, Debug, Default)]
pub struct ChannelOptions {
    /// Topic for a text channel, limited to 1024 characters.
    pub topic: Option<String>,
    /// Whether the channel is marked age-restricted.
    pub nsfw: Option<bool>,
    /// Slowmode in seconds, 0..=21600.
    pub slowmode_seconds: Option<u16>,
    /// Parent category for the new channel.
    pub category_id: Option<ChannelId>,
    /// Requested channel position within the guild.
    pub position: Option<u16>,
    /// Voice only.
    pub bitrate: Option<u32>,
    /// Voice only.
    pub user_limit: Option<u32>,
    /// Permission overwrites to apply to the new channel.
    pub overwrites: Vec<ChannelOverwrite>,
}

impl ChannelOptions {
    /// Create channel options with Discord's default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a text channel's topic, limited to 1024 characters.
    pub fn topic(mut self, topic: impl Into<String>) -> Self {
        self.topic = Some(topic.into());
        self
    }

    /// Choose whether to mark the channel age-restricted.
    pub fn nsfw(mut self, nsfw: bool) -> Self {
        self.nsfw = Some(nsfw);
        self
    }

    /// Set the per-user message delay, from 0 through 21600 seconds.
    pub fn slowmode_seconds(mut self, seconds: u16) -> Self {
        self.slowmode_seconds = Some(seconds);
        self
    }

    /// Place the channel in the given category.
    pub fn category_id(mut self, category_id: ChannelId) -> Self {
        self.category_id = Some(category_id);
        self
    }

    /// Set the channel's requested position in the guild.
    pub fn position(mut self, position: u16) -> Self {
        self.position = Some(position);
        self
    }

    /// Set a voice channel's bitrate in bits per second.
    pub fn bitrate(mut self, bitrate: u32) -> Self {
        self.bitrate = Some(bitrate);
        self
    }

    /// Set a voice channel's member limit; zero means unlimited.
    pub fn user_limit(mut self, user_limit: u32) -> Self {
        self.user_limit = Some(user_limit);
        self
    }

    /// Replace the permission overwrites used when creating the channel.
    pub fn overwrites(mut self, overwrites: Vec<ChannelOverwrite>) -> Self {
        self.overwrites = overwrites;
        self
    }

    fn validate(&self) -> Result<()> {
        if let Some(topic) = &self.topic {
            let len = topic.chars().count();
            if len > 1024 {
                return Err(Error::other(format!(
                    "channel topic must be at most 1024 characters, got {len}"
                )));
            }
        }
        if let Some(seconds) = self.slowmode_seconds {
            if seconds > 21600 {
                return Err(Error::other(format!(
                    "slowmode must be 0..=21600 seconds, got {seconds}"
                )));
            }
        }
        Ok(())
    }

    fn build(&self, name: &str, kind: serenity::model::channel::ChannelType) -> CreateChannel<'_> {
        let mut builder = CreateChannel::new(name).kind(kind);
        if let Some(topic) = &self.topic {
            builder = builder.topic(topic.clone());
        }
        if let Some(nsfw) = self.nsfw {
            builder = builder.nsfw(nsfw);
        }
        if let Some(seconds) = self.slowmode_seconds {
            builder = builder.rate_limit_per_user(seconds);
        }
        if let Some(category_id) = self.category_id {
            builder = builder.category(category_id);
        }
        if let Some(position) = self.position {
            builder = builder.position(position);
        }
        if let Some(bitrate) = self.bitrate {
            builder = builder.bitrate(bitrate);
        }
        if let Some(user_limit) = self.user_limit {
            builder = builder.user_limit(user_limit);
        }
        if !self.overwrites.is_empty() {
            builder = builder.permissions(
                self.overwrites
                    .iter()
                    .copied()
                    .map(ChannelOverwrite::to_serenity),
            );
        }
        builder
    }
}

/// Options for editing a channel or category. `category` is
/// two-level on purpose: `None` leaves the category unchanged,
/// `Some(None)` moves the channel out of its category, and
/// `Some(Some(id))` moves it into that category.
#[derive(Clone, Debug, Default)]
pub struct EditChannelOptions {
    /// Replacement channel name; absent leaves the name unchanged.
    pub name: Option<String>,
    /// Replacement text-channel topic, limited to 1024 characters.
    pub topic: Option<String>,
    /// Whether to mark the channel age-restricted.
    pub nsfw: Option<bool>,
    /// Replacement per-user message delay, from 0 through 21600 seconds.
    pub slowmode_seconds: Option<u16>,
    /// Category change: absent keeps it, `Some(None)` removes it, and `Some(Some(id))` sets it.
    pub category: Option<Option<ChannelId>>,
    /// Replacement position within the guild.
    pub position: Option<u16>,
    /// Replacement voice bitrate in bits per second.
    pub bitrate: Option<u32>,
    /// Replacement voice member limit; zero means unlimited.
    pub user_limit: Option<u32>,
    /// Replacement permission overwrites; absent preserves the existing list.
    pub overwrites: Option<Vec<ChannelOverwrite>>,
}

impl EditChannelOptions {
    /// Create an edit that leaves every channel property unchanged.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the replacement name, which must contain 1–100 characters.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Set the replacement text-channel topic, limited to 1024 characters.
    pub fn topic(mut self, topic: impl Into<String>) -> Self {
        self.topic = Some(topic.into());
        self
    }

    /// Choose whether to mark the channel age-restricted.
    pub fn nsfw(mut self, nsfw: bool) -> Self {
        self.nsfw = Some(nsfw);
        self
    }

    /// Set the replacement per-user message delay, from 0 through 21600 seconds.
    pub fn slowmode_seconds(mut self, seconds: u16) -> Self {
        self.slowmode_seconds = Some(seconds);
        self
    }

    /// Move the channel into a category, or out of its category with `None`.
    pub fn category(mut self, category: Option<ChannelId>) -> Self {
        self.category = Some(category);
        self
    }

    /// Set the replacement position within the guild.
    pub fn position(mut self, position: u16) -> Self {
        self.position = Some(position);
        self
    }

    /// Set the replacement voice bitrate in bits per second.
    pub fn bitrate(mut self, bitrate: u32) -> Self {
        self.bitrate = Some(bitrate);
        self
    }

    /// Set the replacement voice member limit; zero means unlimited.
    pub fn user_limit(mut self, user_limit: u32) -> Self {
        self.user_limit = Some(user_limit);
        self
    }

    /// Replace the channel's permission overwrite list.
    pub fn overwrites(mut self, overwrites: Vec<ChannelOverwrite>) -> Self {
        self.overwrites = Some(overwrites);
        self
    }

    fn validate(&self) -> Result<()> {
        if let Some(name) = &self.name {
            validate_name("channel", name)?;
        }
        if let Some(topic) = &self.topic {
            let len = topic.chars().count();
            if len > 1024 {
                return Err(Error::other(format!(
                    "channel topic must be at most 1024 characters, got {len}"
                )));
            }
        }
        if let Some(seconds) = self.slowmode_seconds {
            if seconds > 21600 {
                return Err(Error::other(format!(
                    "slowmode must be 0..=21600 seconds, got {seconds}"
                )));
            }
        }
        Ok(())
    }

    fn build(&self) -> EditChannel<'_> {
        let mut builder = EditChannel::new();
        if let Some(name) = &self.name {
            builder = builder.name(name.clone());
        }
        if let Some(topic) = &self.topic {
            builder = builder.topic(topic.clone());
        }
        if let Some(nsfw) = self.nsfw {
            builder = builder.nsfw(nsfw);
        }
        if let Some(seconds) = self.slowmode_seconds {
            builder = builder.rate_limit_per_user(seconds);
        }
        if let Some(category) = self.category {
            builder = builder.category(category);
        }
        if let Some(position) = self.position {
            builder = builder.position(position);
        }
        if let Some(bitrate) = self.bitrate {
            builder = builder.bitrate(bitrate);
        }
        if let Some(user_limit) = self.user_limit {
            builder = builder.user_limit(user_limit);
        }
        if let Some(overwrites) = &self.overwrites {
            builder = builder.permissions(
                overwrites
                    .iter()
                    .copied()
                    .map(ChannelOverwrite::to_serenity),
            );
        }
        builder
    }
}

// ── AutoMod ──────────────────────────────────────────────────────────────────

/// What makes an AutoMod rule fire. The event type is always
/// "message sent" in this version of the framework.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoModTrigger {
    /// Block messages containing any of `keywords` (Discord matches
    /// substrings and `*` wildcards), unless they match `allow_list`.
    Keyword {
        /// Keyword patterns to block; the list must not be empty.
        keywords: Vec<String>,
        /// Patterns exempted from the keyword filter.
        allow_list: Vec<String>,
    },
    /// Block messages matching Discord's built-in keyword presets.
    KeywordPreset {
        /// Discord keyword presets to enable; the list must not be empty.
        presets: Vec<KeywordPresetType>,
        /// Patterns exempted from the preset filter.
        allow_list: Vec<String>,
    },
}

impl AutoModTrigger {
    fn validate(&self) -> Result<()> {
        match self {
            Self::Keyword { keywords, .. } if keywords.is_empty() => {
                Err(Error::other("keyword trigger needs at least one keyword"))
            }
            Self::KeywordPreset { presets, .. } if presets.is_empty() => Err(Error::other(
                "keyword preset trigger needs at least one preset",
            )),
            _ => Ok(()),
        }
    }

    fn to_serenity(&self) -> Trigger {
        match self {
            Self::Keyword {
                keywords,
                allow_list,
            } => Trigger::Keyword {
                strings: keywords.clone(),
                regex_patterns: Vec::new(),
                allow_list: allow_list.clone(),
            },
            Self::KeywordPreset {
                presets,
                allow_list,
            } => Trigger::KeywordPreset {
                presets: presets.clone(),
                allow_list: allow_list.clone(),
            },
        }
    }
}

/// One action an AutoMod rule takes when it fires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoModAction {
    /// Block the message; `custom_message` is shown to the author.
    BlockMessage {
        /// Explanation shown to the author when their message is blocked.
        custom_message: Option<String>,
    },
    /// Post an alert in this channel.
    SendAlert(ChannelId),
    /// Timeout the author for this long (positive, at most 28 days).
    Timeout(Duration),
}

impl AutoModAction {
    fn validate(&self) -> Result<()> {
        const MAX_TIMEOUT: Duration = Duration::from_secs(28 * 24 * 60 * 60);
        match self {
            Self::Timeout(duration) if duration.is_zero() || *duration > MAX_TIMEOUT => Err(
                Error::other("automod timeout must be positive and at most 28 days"),
            ),
            _ => Ok(()),
        }
    }

    fn to_serenity(&self) -> Action {
        match self {
            Self::BlockMessage { custom_message } => Action::BlockMessage {
                custom_message: custom_message.clone(),
            },
            Self::SendAlert(channel_id) => Action::Alert(*channel_id),
            Self::Timeout(duration) => Action::Timeout(*duration),
        }
    }
}

/// Builder for an AutoMod rule (framework-owned; see [`Context::create_automod_rule`]).
#[derive(Clone, Debug)]
pub struct AutoModRuleBuilder {
    /// Rule name, containing 1–100 characters.
    pub name: String,
    /// Keyword filter that triggers this rule.
    pub trigger: AutoModTrigger,
    /// Actions taken on a match; at least one is required.
    pub actions: Vec<AutoModAction>,
    /// Whether Discord enforces the rule.
    pub enabled: bool,
    /// Roles whose members are exempt from this rule.
    pub exempt_role_ids: Vec<RoleId>,
    /// Channels exempt from this rule.
    pub exempt_channel_ids: Vec<ChannelId>,
}

impl AutoModRuleBuilder {
    /// Create an enabled keyword rule; add at least one action before submitting it.
    pub fn keyword(name: impl Into<String>, keywords: Vec<String>) -> Self {
        Self {
            name: name.into(),
            trigger: AutoModTrigger::Keyword {
                keywords,
                allow_list: Vec::new(),
            },
            actions: Vec::new(),
            enabled: true,
            exempt_role_ids: Vec::new(),
            exempt_channel_ids: Vec::new(),
        }
    }

    /// Create an enabled preset rule; add at least one action before submitting it.
    pub fn keyword_preset(name: impl Into<String>, presets: Vec<KeywordPresetType>) -> Self {
        Self {
            name: name.into(),
            trigger: AutoModTrigger::KeywordPreset {
                presets,
                allow_list: Vec::new(),
            },
            actions: Vec::new(),
            enabled: true,
            exempt_role_ids: Vec::new(),
            exempt_channel_ids: Vec::new(),
        }
    }

    /// Append an action to execute when the rule matches.
    pub fn action(mut self, action: AutoModAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Replace the patterns exempted from the rule's keyword filter.
    pub fn allow_list(mut self, allow_list: Vec<String>) -> Self {
        match &mut self.trigger {
            AutoModTrigger::Keyword {
                allow_list: list, ..
            }
            | AutoModTrigger::KeywordPreset {
                allow_list: list, ..
            } => *list = allow_list,
        }
        self
    }

    /// Choose whether Discord enforces the rule.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Replace the roles exempted from the rule.
    pub fn exempt_roles(mut self, role_ids: Vec<RoleId>) -> Self {
        self.exempt_role_ids = role_ids;
        self
    }

    /// Replace the channels exempted from the rule.
    pub fn exempt_channels(mut self, channel_ids: Vec<ChannelId>) -> Self {
        self.exempt_channel_ids = channel_ids;
        self
    }

    fn validate(&self) -> Result<()> {
        validate_name("automod rule", &self.name)?;
        self.trigger.validate()?;
        if self.actions.is_empty() {
            return Err(Error::other("automod rule needs at least one action"));
        }
        for action in &self.actions {
            action.validate()?;
        }
        Ok(())
    }

    fn build(&self) -> EditAutoModRule<'static> {
        EditAutoModRule::new()
            .name(self.name.clone())
            .event_type(EventType::MessageSend)
            .trigger(self.trigger.to_serenity())
            .actions(
                self.actions
                    .iter()
                    .map(AutoModAction::to_serenity)
                    .collect(),
            )
            .enabled(self.enabled)
            .exempt_roles(self.exempt_role_ids.iter().copied())
            .exempt_channels(self.exempt_channel_ids.iter().copied())
    }
}

// ── Context implementation ───────────────────────────────────────────────────

impl Context {
    fn admin_cache_http(&self) -> (&Arc<serenity::cache::Cache>, &serenity::http::Http) {
        (&self.cache, &self.http)
    }

    // ── Roles ──

    /// Create a role in the invocation's guild. Requires the bot's
    /// MANAGE_ROLES permission. Does not authorize the invoker.
    pub async fn create_role(&self, options: RoleOptions) -> Result<Role> {
        let guild = admin_guild(self)?;
        options.validate(true)?;
        guild
            .create_role(self.admin_cache_http(), options.build())
            .await
            .map_err(|e| admin_error(e, "MANAGE_ROLES for role creation"))
    }

    /// Edit a role in the invocation's guild. Requires MANAGE_ROLES.
    pub async fn edit_role(&self, role_id: RoleId, options: RoleOptions) -> Result<Role> {
        let guild = admin_guild(self)?;
        options.validate(false)?;
        guild
            .edit_role(self.admin_cache_http(), role_id, options.build())
            .await
            .map_err(|e| admin_error(e, "MANAGE_ROLES for role editing"))
    }

    /// Delete a role from the invocation's guild. Requires MANAGE_ROLES.
    pub async fn delete_role(&self, role_id: RoleId) -> Result<()> {
        let guild = admin_guild(self)?;
        self.http
            .delete_role(guild, role_id, None)
            .await
            .map_err(|e| admin_error(e, "MANAGE_ROLES for role deletion"))
    }

    /// Give a role to a member. Requires MANAGE_ROLES and the bot's
    /// top role above the target role (Discord enforces this).
    pub async fn add_role(&self, user_id: UserId, role_id: RoleId) -> Result<()> {
        let guild = admin_guild(self)?;
        self.http
            .add_member_role(guild, user_id, role_id, None)
            .await
            .map_err(|e| admin_error(e, "MANAGE_ROLES for assigning a role"))
    }

    /// Remove a role from a member. Requires MANAGE_ROLES.
    pub async fn remove_role(&self, user_id: UserId, role_id: RoleId) -> Result<()> {
        let guild = admin_guild(self)?;
        self.http
            .remove_member_role(guild, user_id, role_id, None)
            .await
            .map_err(|e| admin_error(e, "MANAGE_ROLES for removing a role"))
    }

    /// Move a role to a new position and return the guild's full
    /// role list as Discord re-sorted it. Positions are relative:
    /// Discord re-numbers roles around the moved one, and the bot
    /// cannot move roles above its own top role. Requires
    /// MANAGE_ROLES.
    pub async fn set_role_position(&self, role_id: RoleId, position: u16) -> Result<Vec<Role>> {
        let guild = admin_guild(self)?;
        self.http
            .edit_role_position(guild, role_id, position, None)
            .await
            .map_err(|e| admin_error(e, "MANAGE_ROLES for moving a role"))
    }

    // ── Channels & categories ──

    /// Create a text channel in the invocation's guild.
    /// Requires the bot's MANAGE_CHANNELS permission.
    pub async fn create_text_channel(
        &self,
        name: impl Into<String>,
        options: ChannelOptions,
    ) -> Result<GuildChannel> {
        self.create_channel_kind(
            name.into(),
            serenity::model::channel::ChannelType::Text,
            options,
        )
        .await
    }

    /// Create a voice channel in the invocation's guild.
    /// Requires MANAGE_CHANNELS.
    pub async fn create_voice_channel(
        &self,
        name: impl Into<String>,
        options: ChannelOptions,
    ) -> Result<GuildChannel> {
        self.create_channel_kind(
            name.into(),
            serenity::model::channel::ChannelType::Voice,
            options,
        )
        .await
    }

    /// Create a category in the invocation's guild. A category is a
    /// channel; deleting it later does **not** delete the channels
    /// inside it — they become uncategorized (Discord behavior).
    /// Requires MANAGE_CHANNELS.
    pub async fn create_category(
        &self,
        name: impl Into<String>,
        options: ChannelOptions,
    ) -> Result<GuildChannel> {
        self.create_channel_kind(
            name.into(),
            serenity::model::channel::ChannelType::Category,
            options,
        )
        .await
    }

    async fn create_channel_kind(
        &self,
        name: String,
        kind: serenity::model::channel::ChannelType,
        options: ChannelOptions,
    ) -> Result<GuildChannel> {
        let guild = admin_guild(self)?;
        validate_name("channel", &name)?;
        options.validate()?;
        guild
            .create_channel(self.admin_cache_http(), options.build(&name, kind))
            .await
            .map_err(|e| admin_error(e, "MANAGE_CHANNELS for channel creation"))
    }

    /// Edit a channel or category in the invocation's guild,
    /// including moving it into or out of a category (see
    /// [`EditChannelOptions::category`]). Requires MANAGE_CHANNELS.
    pub async fn edit_channel(
        &self,
        channel_id: ChannelId,
        options: EditChannelOptions,
    ) -> Result<GuildChannel> {
        admin_guild(self)?;
        options.validate()?;
        self.http
            .edit_channel(channel_id, &options.build(), None)
            .await
            .map_err(|e| admin_error(e, "MANAGE_CHANNELS for channel editing"))
    }

    /// Edit a category (name, position, overwrites). Same operation
    /// as [`Context::edit_channel`]; categories are channels.
    pub async fn edit_category(
        &self,
        category_id: ChannelId,
        options: EditChannelOptions,
    ) -> Result<GuildChannel> {
        self.edit_channel(category_id, options).await
    }

    /// Delete a channel in the invocation's guild.
    /// Requires MANAGE_CHANNELS.
    pub async fn delete_channel(&self, channel_id: ChannelId) -> Result<()> {
        admin_guild(self)?;
        self.http
            .delete_channel(channel_id, None)
            .await
            .map(|_| ())
            .map_err(|e| admin_error(e, "MANAGE_CHANNELS for channel deletion"))
    }

    /// Delete a category. The channels inside it are **not**
    /// deleted; they become uncategorized (Discord behavior).
    /// Requires MANAGE_CHANNELS.
    pub async fn delete_category(&self, category_id: ChannelId) -> Result<()> {
        self.delete_channel(category_id).await
    }

    // ── AutoMod ──

    /// Create an AutoMod rule in the invocation's guild (event type
    /// is always "message sent"). Requires the bot's MANAGE_GUILD
    /// permission. Does not authorize the invoker.
    pub async fn create_automod_rule(&self, builder: AutoModRuleBuilder) -> Result<AutoModRule> {
        let guild = admin_guild(self)?;
        builder.validate()?;
        guild
            .create_automod_rule(self.admin_cache_http(), builder.build())
            .await
            .map_err(|e| admin_error(e, "MANAGE_GUILD for automod rule creation"))
    }

    /// List the invocation guild's AutoMod rules. Requires MANAGE_GUILD.
    pub async fn list_automod_rules(&self) -> Result<Vec<AutoModRule>> {
        let guild = admin_guild(self)?;
        self.http
            .get_automod_rules(guild)
            .await
            .map_err(|e| admin_error(e, "MANAGE_GUILD for listing automod rules"))
    }

    /// Replace an AutoMod rule's definition. Requires MANAGE_GUILD.
    pub async fn edit_automod_rule(
        &self,
        rule_id: RuleId,
        builder: AutoModRuleBuilder,
    ) -> Result<AutoModRule> {
        let guild = admin_guild(self)?;
        builder.validate()?;
        guild
            .edit_automod_rule(self.admin_cache_http(), rule_id, builder.build())
            .await
            .map_err(|e| admin_error(e, "MANAGE_GUILD for automod rule editing"))
    }

    /// Delete an AutoMod rule. Requires MANAGE_GUILD.
    pub async fn delete_automod_rule(&self, rule_id: RuleId) -> Result<()> {
        let guild = admin_guild(self)?;
        self.http
            .delete_automod_rule(guild, rule_id, None)
            .await
            .map_err(|e| admin_error(e, "MANAGE_GUILD for automod rule deletion"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_name_validation() {
        assert!(RoleOptions::new().validate(true).is_err());
        assert!(RoleOptions::new().name("").validate(true).is_err());
        assert!(RoleOptions::new()
            .name("x".repeat(101))
            .validate(true)
            .is_err());
        assert!(RoleOptions::new().name("Moderator").validate(true).is_ok());
        // Editing does not require a name.
        assert!(RoleOptions::new().validate(false).is_ok());
        // Building with every field set must not panic.
        let _ = RoleOptions::new()
            .name("Mod")
            .color(Color::BLURPLE)
            .permissions(Permissions::MANAGE_MESSAGES)
            .hoist(true)
            .mentionable(true)
            .build();
    }

    #[test]
    fn channel_validation() {
        let too_long_topic = ChannelOptions::new().topic("x".repeat(1025));
        assert!(too_long_topic.validate().is_err());
        let bad_slowmode = ChannelOptions::new().slowmode_seconds(21601);
        assert!(bad_slowmode.validate().is_err());
        assert!(ChannelOptions::new()
            .topic("ok")
            .slowmode_seconds(21600)
            .validate()
            .is_ok());
        assert!(validate_name("channel", "").is_err());
        assert!(validate_name("channel", &"x".repeat(101)).is_err());
        assert!(validate_name("channel", "general").is_ok());
    }

    #[test]
    fn overwrite_mapping_per_target() {
        let role = ChannelOverwrite::role(
            RoleId::new(10),
            Permissions::VIEW_CHANNEL,
            Permissions::SEND_MESSAGES,
        )
        .to_serenity();
        assert_eq!(role.kind, PermissionOverwriteType::Role(RoleId::new(10)));
        assert_eq!(role.allow, Permissions::VIEW_CHANNEL);
        assert_eq!(role.deny, Permissions::SEND_MESSAGES);

        let member = ChannelOverwrite::member(
            UserId::new(20),
            Permissions::SEND_MESSAGES,
            Permissions::VIEW_CHANNEL,
        )
        .to_serenity();
        assert_eq!(
            member.kind,
            PermissionOverwriteType::Member(UserId::new(20))
        );
        assert_eq!(member.allow, Permissions::SEND_MESSAGES);
        assert_eq!(member.deny, Permissions::VIEW_CHANNEL);
    }

    #[test]
    fn automod_validation() {
        let empty_keywords =
            AutoModRuleBuilder::keyword("rule", vec![]).action(AutoModAction::BlockMessage {
                custom_message: None,
            });
        assert!(empty_keywords.validate().is_err());

        let empty_presets = AutoModRuleBuilder::keyword_preset("rule", vec![]).action(
            AutoModAction::BlockMessage {
                custom_message: None,
            },
        );
        assert!(empty_presets.validate().is_err());

        let no_actions = AutoModRuleBuilder::keyword("rule", vec!["spam".into()]);
        assert!(no_actions.validate().is_err());

        let zero_timeout = AutoModRuleBuilder::keyword("rule", vec!["spam".into()])
            .action(AutoModAction::Timeout(Duration::ZERO));
        assert!(zero_timeout.validate().is_err());

        let huge_timeout = AutoModRuleBuilder::keyword("rule", vec!["spam".into()]).action(
            AutoModAction::Timeout(Duration::from_secs(29 * 24 * 60 * 60)),
        );
        assert!(huge_timeout.validate().is_err());

        let long_name = AutoModRuleBuilder::keyword("x".repeat(101), vec!["spam".into()]).action(
            AutoModAction::BlockMessage {
                custom_message: None,
            },
        );
        assert!(long_name.validate().is_err());

        let ok = AutoModRuleBuilder::keyword("rule", vec!["spam".into()])
            .action(AutoModAction::Timeout(Duration::from_secs(3600)));
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn automod_payload_mapping() {
        let builder = AutoModRuleBuilder::keyword("no spam", vec!["spam".into(), "scam*".into()])
            .allow_list(vec!["scamper".into()])
            .action(AutoModAction::BlockMessage {
                custom_message: Some("be nice".into()),
            })
            .action(AutoModAction::SendAlert(ChannelId::new(30)))
            .action(AutoModAction::Timeout(Duration::from_secs(600)))
            .exempt_roles(vec![RoleId::new(40)]);
        builder.validate().unwrap();

        match builder.trigger.to_serenity() {
            Trigger::Keyword {
                strings,
                regex_patterns,
                allow_list,
            } => {
                assert_eq!(strings, vec!["spam".to_string(), "scam*".to_string()]);
                assert!(regex_patterns.is_empty());
                assert_eq!(allow_list, vec!["scamper".to_string()]);
            }
            other => panic!("expected keyword trigger, got {other:?}"),
        }

        let actions: Vec<Action> = builder
            .actions
            .iter()
            .map(AutoModAction::to_serenity)
            .collect();
        assert!(matches!(
            &actions[0],
            Action::BlockMessage { custom_message: Some(m) } if m == "be nice"
        ));
        assert!(matches!(actions[1], Action::Alert(id) if id == ChannelId::new(30)));
        assert!(matches!(
            actions[2],
            Action::Timeout(d) if d == Duration::from_secs(600)
        ));

        let preset = AutoModRuleBuilder::keyword_preset(
            "clean chat",
            vec![KeywordPresetType::Profanity, KeywordPresetType::Slurs],
        );
        match preset.trigger.to_serenity() {
            Trigger::KeywordPreset { presets, .. } => {
                assert_eq!(
                    presets,
                    vec![KeywordPresetType::Profanity, KeywordPresetType::Slurs]
                );
            }
            other => panic!("expected preset trigger, got {other:?}"),
        }

        // The full builder conversion must produce a serenity builder.
        let _ = builder.build();
    }
}
