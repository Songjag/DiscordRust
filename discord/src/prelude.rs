//! Convenience re-exports for typical bot code.
//!
//! ```rust
//! use discord::prelude::*;
//! let _bot = Bot::new("!");
//! let _embed = Embed::new().title("Pong!").color(Color::GREEN);
//! ```
//!
//! Per DESIGN.md, the prelude contains exactly the user-facing API: `Bot`,
//! `Context`, `Embed`, `Color`, model types, all proc-macros, and `env`.
//! Internal types (serenity wrappers, `Cog` trait, `Command`, `CommandTree`,
//! `EventHandler`, etc.) are intentionally excluded.

// ── Error types ────────────────────────────────────────────────────────────────
pub use crate::error::{Error, Result};

// ── Bot ───────────────────────────────────────────────────────────────────────
pub use crate::client::{shard_for_guild, BotState, SessionStartLimit, ShardInfo, ShardLatency};
pub use crate::ext::commands::Bot;
pub use crate::ext::commands::FrameworkMessages;
pub use crate::ext::tasks::TaskLoop;

// ── Context ────────────────────────────────────────────────────────────────────
pub use crate::ext::commands::{Context, ResponseBuilder};
pub use crate::ui::Paginator;
pub use crate::voice::VoiceCall;
pub use crate::webhook::{Webhook, WebhookEdit, WebhookInfo};

// ── Gateway intents ───────────────────────────────────────────────────────────
pub use crate::gateway::Intents;

// ── Embed & Color ──────────────────────────────────────────────────────────────
pub use crate::model::{Activity, Color, Embed, Status};

// ── Common model types ────────────────────────────────────────────────────────
pub use crate::model::{
    AnswerId, Attachment, AuditLogAction, AuditLogEntry, AuditLogEntryId, AutoModActionExecution,
    AutoModRule, BulkBanResponse, Channel, ChannelId, CommandPermissions, CurrentUser, Emoji,
    Entitlement, ForumTagId, GatewayEvent, Guild, GuildId, Integration, IntegrationId, Invite,
    KeywordPresetType, Member, Message, Permissions, Presence, RichInvite, Role, RoleId, RuleId,
    ScheduledEvent, ScheduledEventId, ScheduledEventKind, ScheduledEventUser, SoundId, Soundboard,
    StageInstance, Sticker, StickerId, ThreadMember, Timestamp, Typing, User, UserId,
};
pub use crate::model::{PollAnswerResult, PollSnapshot};

// ── Guild administration ──────────────────────────────────────────────────────
pub use crate::ext::commands::{
    AutoModAction, AutoModRuleBuilder, AutoModTrigger, ChannelOptions, ChannelOverwrite,
    EditChannelOptions, OverwriteTarget, RoleOptions,
};

// ── Context helpers đợt 2 ────────────────────────────────────────────────────
pub use crate::ext::commands::{
    AuditLogQuery, EditSoundboardOptions, ForumPostOptions, InviteOptions, SoundboardOptions,
};

// ── Giới hạn chạy đồng thời ──────────────────────────────────────────────────
pub use crate::ext::commands::PurgeFilter;
pub use crate::ext::commands::UnicodeEmoji;
pub use crate::ext::commands::{ConcurrencyScope, MaxConcurrency};

// ── Duration (re-export from std) ──────────────────────────────────────────────
pub use std::time::Duration;

// ── env helper ────────────────────────────────────────────────────────────────
pub use crate::env;

// ── async_trait (needed by macro-generated code) ─────────────────────────────
pub use async_trait::async_trait;

// ── Proc-macros — DESIGN.md standard names ────────────────────────────────────
pub use discord_macros::{
    button, check, cog, command, context_menu, cooldown, event, group, hybrid, input, listener,
    modal, on_error, r#loop, select, setup, slash, view,
};
// Derive macros for prefix-command argument conversion.
pub use discord_macros::{Choices, Flags};
