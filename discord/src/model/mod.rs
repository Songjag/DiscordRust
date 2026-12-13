//! Discord model types.
//!
//! Selectively re-exports serenity types the public API needs, plus
//! framework-defined wrappers (`Embed`, `Color`) that hide serenity behind
//! a clean builder API per DESIGN.md.

// ── ID types ─────────────────────────────────────────────────────────────────
pub use serenity::model::id::{
    AnswerId, ApplicationId, AttachmentId, AuditLogEntryId, ChannelId, EmojiId, ForumTagId,
    GuildId, IntegrationId, MessageId, RoleId, RuleId, SoundId, StickerId, UserId, WebhookId,
};

pub mod poll;
pub use poll::{PollAnswerResult, PollSnapshot};

// ── AutoMod ─────────────────────────────────────────────────────────────────
pub use serenity::model::guild::automod::{
    Action as AutoModRuleAction, ActionExecution as AutoModActionExecution, KeywordPresetType,
    Rule as AutoModRule, Trigger as AutoModRuleTrigger,
};

// ── Gateway events & related models (đợt mở rộng sự kiện) ────────────────────
pub use serenity::gateway::ShardStageUpdateEvent;
pub use serenity::model::application::CommandPermissions;
pub use serenity::model::channel::StageInstance;
pub use serenity::model::event::Event as GatewayEvent;
pub use serenity::model::event::{
    ChannelPinsUpdateEvent, GuildMembersChunkEvent, GuildScheduledEventUserAddEvent,
    GuildScheduledEventUserRemoveEvent, MessagePollVoteAddEvent, MessagePollVoteRemoveEvent,
    ResumedEvent, SoundboardSoundCreateEvent, SoundboardSoundDeleteEvent,
    SoundboardSoundUpdateEvent, SoundboardSoundsEvent, SoundboardSoundsUpdateEvent,
    ThreadListSyncEvent, ThreadMembersUpdateEvent, TypingStartEvent, VoiceServerUpdateEvent,
};
pub use serenity::model::gateway::Presence;
pub use serenity::model::guild::audit_log::AuditLogEntry;
pub use serenity::model::guild::Integration;
pub use serenity::model::monetization::Entitlement;
pub use serenity::model::prelude::ThreadMember;
pub use serenity::model::sticker::Sticker;
pub use serenity::model::user::CurrentUser;

// ── Context helper đợt 2 (audit/invite/soundboard/bulk ban/typing) ──────────
pub use serenity::http::Typing;
pub use serenity::model::guild::audit_log::Action as AuditLogAction;
pub use serenity::model::guild::BulkBanResponse;
pub use serenity::model::invite::{Invite, RichInvite};
pub use serenity::model::soundboard::Soundboard;

// ── User / member ─────────────────────────────────────────────────────────────
pub use serenity::model::guild::{Member, PartialMember, Role};
pub use serenity::model::user::User;

// ── Guild ─────────────────────────────────────────────────────────────────────
pub use serenity::model::guild::{Guild, PartialGuild, UnavailableGuild};
pub use serenity::model::guild::{ScheduledEvent, ScheduledEventUser};
pub use serenity::model::id::ScheduledEventId;
pub(crate) mod scheduled_event;
pub use scheduled_event::ScheduledEventKind;

// ── Channel ───────────────────────────────────────────────────────────────────
pub use serenity::model::channel::PartialGuildChannel;
pub use serenity::model::channel::{Channel, GuildChannel, PartialChannel, PrivateChannel};

// ── Message ───────────────────────────────────────────────────────────────────
pub use serenity::model::channel::{Message, Reaction, ReactionType};

// ── Permissions ───────────────────────────────────────────────────────────────
pub use serenity::model::permissions::Permissions;

// ── Application / interaction ─────────────────────────────────────────────────
pub use serenity::model::application::Interaction as SerenityInteraction;

// ── Gateway / presence ────────────────────────────────────────────────────────
pub use serenity::model::gateway::Ready;
pub use serenity::model::voice::VoiceState;

// ── Emoji ─────────────────────────────────────────────────────────────────────
pub use serenity::model::guild::Emoji;

// ── Timestamp ─────────────────────────────────────────────────────────────────
pub use serenity::model::Timestamp;

// ── Attachment ────────────────────────────────────────────────────────────────
pub use serenity::model::channel::Attachment;

// ── Gateway event payloads ────────────────────────────────────────────────────
pub use serenity::model::event::{
    GuildMemberUpdateEvent, InviteCreateEvent, InviteDeleteEvent, MessageUpdateEvent,
};

// ── Embed ─────────────────────────────────────────────────────────────────────

use serenity::builder::CreateEmbed;

/// A rich embed — builder-style, sent via `ctx.send(embed)`.
///
/// Hides serenity's `CreateEmbed` behind a clean API per DESIGN.md mục 5.
#[derive(Clone, Debug, Default)]
pub struct Embed {
    pub(crate) title: Option<String>,
    pub(crate) title_url: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) color: Option<u32>,
    pub(crate) fields: Vec<(String, String, bool)>,
    pub(crate) footer: Option<String>,
    pub(crate) thumbnail: Option<String>,
    pub(crate) image: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) timestamp: Option<serenity::model::Timestamp>,
}

impl Embed {
    /// Create an empty embed — chain builder methods.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the embed title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Set the link opened when the embed title is clicked.
    pub fn title_url(mut self, url: impl Into<String>) -> Self {
        self.title_url = Some(url.into());
        self
    }

    /// Set the embed's main description text.
    pub fn description(mut self, desc: impl Into<String>) -> Self {
        self.description = Some(desc.into());
        self
    }

    /// Set the color of the embed's accent bar.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color.0);
        self
    }

    /// Append a named field, optionally displayed inline with adjacent fields.
    pub fn field(
        mut self,
        name: impl Into<String>,
        value: impl Into<String>,
        inline: bool,
    ) -> Self {
        self.fields.push((name.into(), value.into(), inline));
        self
    }

    /// Set the footer text beneath the embed.
    pub fn footer(mut self, text: impl Into<String>) -> Self {
        self.footer = Some(text.into());
        self
    }

    /// Set the thumbnail image URL.
    pub fn thumbnail(mut self, url: impl Into<String>) -> Self {
        self.thumbnail = Some(url.into());
        self
    }

    /// Set the main image URL.
    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.image = Some(url.into());
        self
    }

    /// Set the displayed author name.
    pub fn author(mut self, name: impl Into<String>) -> Self {
        self.author = Some(name.into());
        self
    }

    /// Set timestamp to now.
    pub fn now(mut self) -> Self {
        self.timestamp = Some(serenity::model::Timestamp::now());
        self
    }

    /// Set a specific timestamp.
    pub fn timestamp(mut self, ts: serenity::model::Timestamp) -> Self {
        self.timestamp = Some(ts);
        self
    }

    /// Convert to serenity's CreateEmbed (internal).
    pub(crate) fn to_serenity(&self) -> CreateEmbed {
        let mut builder = CreateEmbed::new();
        if let Some(title) = &self.title {
            builder = builder.title(title);
        }
        if let Some(url) = &self.title_url {
            builder = builder.url(url);
        }
        if let Some(desc) = &self.description {
            builder = builder.description(desc);
        }
        if let Some(color) = self.color {
            builder = builder.color(color);
        }
        for (name, value, inline) in &self.fields {
            builder = builder.field(name, value, *inline);
        }
        if let Some(footer) = &self.footer {
            builder = builder.footer(serenity::builder::CreateEmbedFooter::new(footer));
        }
        if let Some(url) = &self.thumbnail {
            builder = builder.thumbnail(url);
        }
        if let Some(url) = &self.image {
            builder = builder.image(url);
        }
        if let Some(author) = &self.author {
            builder = builder.author(serenity::builder::CreateEmbedAuthor::new(author));
        }
        if let Some(ts) = &self.timestamp {
            builder = builder.timestamp(*ts);
        }
        builder
    }
}

// ── Color ────────────────────────────────────────────────────────────────────

/// A Discord embed color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub(crate) u32);

impl Color {
    /// Discord's blurple accent color (`#5865F2`).
    pub const BLURPLE: Color = Color(0x5865F2);
    /// Green accent color (`#57F287`).
    pub const GREEN: Color = Color(0x57F287);
    /// Red accent color (`#ED4245`).
    pub const RED: Color = Color(0xED4245);
    /// Gold accent color (`#FEE75C`).
    pub const GOLD: Color = Color(0xFEE75C);
    /// Dark grey accent color (`#4F545C`).
    pub const DARK_GREY: Color = Color(0x4F545C);
    /// White (`#FFFFFF`).
    pub const WHITE: Color = Color(0xFFFFFF);
    /// Black (`#000000`).
    pub const BLACK: Color = Color(0x000000);

    /// Construct a color from its red, green, and blue byte components.
    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color((r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    /// Wrap a packed `0xRRGGBB` color value without validating its range.
    pub fn from(hex: u32) -> Self {
        Color(hex)
    }
}

mod presence;
pub use presence::{Activity, Status};

#[cfg(test)]
mod parity_tests {
    use super::*;

    #[test]
    fn parity_fixture_embed() {
        let input: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/parity/embed.input.json"))
                .unwrap();
        let mut embed = Embed::new()
            .title(input["title"].as_str().unwrap())
            .description(input["description"].as_str().unwrap())
            .color(Color::from(input["color"].as_u64().unwrap() as u32))
            .footer(input["footer"].as_str().unwrap());
        for field in input["fields"].as_array().unwrap() {
            embed = embed.field(
                field["name"].as_str().unwrap(),
                field["value"].as_str().unwrap(),
                field["inline"].as_bool().unwrap(),
            );
        }
        let actual = serde_json::to_value(embed.to_serenity()).unwrap();
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/parity/embed.expected.json"
        ))
        .unwrap();
        assert_eq!(actual, expected);
    }
}
