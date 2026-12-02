//! Detached, read-only metadata snapshots of Bot registrations.
use crate::model::GuildId;

/// Registry namespace. Group children use a qualified `group child` name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CommandKind {
    Prefix,
    PrefixGroup,
    Slash,
    SlashGroup,
    UserContextMenu,
    MessageContextMenu,
}

/// Metadata only: no callbacks, cooldown handles, or registry mutation access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    pub name: String,
    pub kind: CommandKind,
    pub description: Option<String>,
    pub aliases: Vec<String>,
    pub guild_id: Option<GuildId>,
}

/// A detached cog descriptor; does not expose callable lifecycle hooks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CogInfo {
    pub name: String,
}

pub(crate) fn sort_commands(commands: &mut [CommandInfo]) {
    commands.sort_by(|left, right| {
        (&left.name, left.kind, left.guild_id).cmp(&(&right.name, right.kind, right.guild_id))
    });
}
