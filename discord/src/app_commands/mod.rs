//! Application commands (slash commands, context menus).
//!
//! Mirrors `discord.app_commands` from discord.py.

pub mod autocomplete;
pub use autocomplete::{AutocompleteChoice, AutocompleteValue, IntoAutocompleteChoices};
pub mod checks;
pub mod command;
pub mod context;
pub mod context_menu;
pub use context_menu::{ContextMenuCommand, ContextMenuKind};
pub mod errors;
pub mod group;
pub mod params;
pub use params::{SlashArgument, SlashOptionKind, SlashParameter};
pub mod transformer;
pub mod tree;

pub use checks::{AppCheck, BoxedAppCheck};
pub use command::{SlashCallback, SlashCommand, SlashCommandBuilder};
pub use context::AppCommandContext;
pub use errors::{AppCommandError, AppCommandResult};
pub use group::SlashCommandGroup;
pub use transformer::Transformer;
pub use tree::{CommandScope, CommandTree};
