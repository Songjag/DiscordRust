//! Detached, read-only metadata snapshots of Bot registrations.
use crate::model::GuildId;

/// Registry namespace. Group children use a qualified `group child` name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CommandKind {
    /// A standalone prefix command or a prefix-group child.
    Prefix,
    /// A group of prefix commands.
    PrefixGroup,
    /// A standalone slash command or a slash-group child.
    Slash,
    /// A group of slash commands.
    SlashGroup,
    /// An application command in a user's context menu.
    UserContextMenu,
    /// An application command in a message's context menu.
    MessageContextMenu,
}

/// Metadata only: no callbacks, cooldown handles, or registry mutation access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    /// Invocation name, including the parent name for a group child.
    pub name: String,
    /// Registry namespace in which the command is registered.
    pub kind: CommandKind,
    /// Human-readable description, when the command type has one.
    pub description: Option<String>,
    /// Alternative prefix names; slash commands have no aliases.
    pub aliases: Vec<String>,
    /// Guild registration scope, or `None` for global and prefix registrations.
    pub guild_id: Option<GuildId>,
}

/// A detached cog descriptor; does not expose callable lifecycle hooks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CogInfo {
    /// Unique, case-sensitive name of the registered cog.
    pub name: String,
}

pub(crate) fn sort_commands(commands: &mut [CommandInfo]) {
    commands.sort_by(|left, right| {
        (&left.name, left.kind, left.guild_id).cmp(&(&right.name, right.kind, right.guild_id))
    });
}
