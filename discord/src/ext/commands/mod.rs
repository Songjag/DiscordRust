//! `ext.commands` — prefix command framework.
//!
//! This module provides the higher-level bot, command, cog, and context types
//! that sit on top of the core [`crate::client::Client`].
//!
//! The structure mirrors `discord.ext.commands` from discord.py.

pub mod bot;
pub mod checks;
pub mod cog;
pub mod command;
pub mod context;
pub mod converter;
pub mod cooldown;
pub mod errors;
pub mod group;
pub mod guild_admin;
pub mod inspection;
pub mod messages;
pub mod purge;
pub mod uploads;
pub use guild_admin::{
    AutoModAction, AutoModRuleBuilder, AutoModTrigger, ChannelOptions, ChannelOverwrite,
    EditChannelOptions, OverwriteTarget, RoleOptions,
};
pub use purge::PurgeFilter;
pub mod extras;
pub use extras::{
    AuditLogQuery, EditSoundboardOptions, ForumPostOptions, InviteOptions, SoundboardOptions,
};
pub mod concurrency;
pub use concurrency::{ConcurrencyScope, MaxConcurrency};
pub use inspection::{CogInfo, CommandInfo, CommandKind};

pub use bot::Bot;
pub use checks::{BoxedCheck, Check};
pub use cog::Cog;
pub use command::{AutoResult, Command, CommandBuilder, CommandCallback};
pub use context::{Context, IntoSend, IntoView, ResponseBuilder, SendValue, ViewValue};
#[doc(hidden)]
pub use converter::{parse_flag_values, PrefixArguments};
pub use converter::{
    rest_after, tokenize, Converter, FlagArguments, Literal, LiteralValues, PartialMessage,
    UnicodeEmoji,
};
pub use cooldown::{Cooldown, CooldownType};
pub use errors::CommandResult;
pub use group::CommandGroup;
pub use messages::FrameworkMessages;
