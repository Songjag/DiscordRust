//! Command groups.
//!
//! A [`CommandGroup`] is a named parent command that dispatches to child
//! sub-commands. Analogous to `discord.ext.commands.Group`.
//!
//! ```text
//! !admin ban   →  CommandGroup "admin"  →  Command "ban"
//! !admin kick  →  CommandGroup "admin"  →  Command "kick"
//! ```

use std::collections::HashMap;

use crate::ext::commands::command::Command;

/// A group of related sub-commands under a shared parent name.
///
/// Analogous to `discord.ext.commands.Group`.
#[derive(Debug, Clone)]
pub struct CommandGroup {
    /// The parent command name (e.g. `"admin"`).
    pub name: String,
    /// Alternative names for this group.
    pub aliases: Vec<String>,
    /// Short description for help output.
    pub description: Option<String>,
    /// Whether this group itself can be invoked with no sub-command.
    pub invoke_without_command: bool,
    /// The registered sub-commands, keyed by primary name.
    commands: HashMap<String, Command>,
}

impl CommandGroup {
    /// Create a new, empty command group.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            aliases: Vec::new(),
            description: None,
            invoke_without_command: false,
            commands: HashMap::new(),
        }
    }

    /// Add a sub-command to this group.
    ///
    /// Also registers any aliases so they can be looked up directly.
    pub fn add_command(&mut self, cmd: Command) {
        for alias in &cmd.aliases {
            self.commands.insert(alias.clone(), cmd.clone());
        }
        self.commands.insert(cmd.name.clone(), cmd);
    }

    /// Look up a sub-command by name or alias.
    pub fn get_command(&self, name: &str) -> Option<&Command> {
        self.commands.get(name)
    }

    /// Iterate over all sub-commands (unique by primary name).
    pub fn commands(&self) -> impl Iterator<Item = &Command> {
        // Deduplicate by only yielding commands whose key matches primary name.
        self.commands
            .iter()
            .filter(|(k, v)| *k == &v.name)
            .map(|(_, v)| v)
    }

    pub(crate) fn share_hybrid_cooldowns(&mut self, pool: &super::cooldown::HybridCooldowns) {
        for command in self.commands.values_mut() {
            pool.share(&mut command.cooldown);
        }
    }

    pub(crate) fn share_hybrid_limiters(&mut self, pool: &super::concurrency::HybridLimiters) {
        for command in self.commands.values_mut() {
            pool.share(&command.max_concurrency, &mut command.concurrency_limiter);
        }
    }

    /// Remove a sub-command by name.
    pub fn remove_command(&mut self, name: &str) -> Option<Command> {
        if let Some(cmd) = self.commands.remove(name) {
            // Also remove aliases.
            for alias in &cmd.aliases {
                self.commands.remove(alias.as_str());
            }
            return Some(cmd);
        }
        None
    }

    /// All names this group responds to (primary + aliases).
    pub fn all_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }
}
