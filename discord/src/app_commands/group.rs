//! Application command groups.
//!
//! [`SlashCommandGroup`] is a parent slash command that contains sub-commands,
//! analogous to `discord.app_commands.Group`.

use std::collections::HashMap;
use std::sync::Arc;

use crate::app_commands::command::SlashCommand;
use crate::error::{ConversionError, Error, RegistrationError, Result};
use crate::ext::commands::cooldown::Cooldown;

pub(crate) fn route_error(name: &str, reason: impl Into<String>) -> Error {
    ConversionError::ParseFailed {
        input: name.into(),
        target_type: "slash route",
        reason: reason.into(),
    }
    .into()
}
use crate::model::GuildId;
use serenity::builder::{CreateCommand, CreateCommandOption};
use serenity::model::application::{CommandData, CommandDataOptionValue, CommandOptionType};

/// A slash command group (parent) that contains sub-commands.
///
/// Analogous to `discord.app_commands.Group`.
#[derive(Debug, Clone)]
pub struct SlashCommandGroup {
    /// The group name as registered with Discord.
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Localized group names by locale.
    pub name_localizations: Vec<(String, String)>,
    /// Localized group descriptions by locale.
    pub description_localizations: Vec<(String, String)>,
    /// Guild-only restriction.
    pub guild_id: Option<GuildId>,
    /// Shared fallback cooldown for children without their own cooldown.
    pub cooldown: Option<Arc<Cooldown>>,
    /// Sub-commands keyed by name.
    commands: HashMap<String, SlashCommand>,
}

impl SlashCommandGroup {
    /// Create a new empty group.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            name_localizations: Vec::new(),
            description_localizations: Vec::new(),
            guild_id: None,
            cooldown: None,
            commands: HashMap::new(),
        }
    }

    /// Add a localized group name for one locale (e.g. `"vi"`).
    pub fn name_localized(mut self, locale: impl Into<String>, name: impl Into<String>) -> Self {
        self.name_localizations.push((locale.into(), name.into()));
        self
    }

    /// Add a localized group description for one locale (e.g. `"vi"`).
    pub fn description_localized(
        mut self,
        locale: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.description_localizations
            .push((locale.into(), description.into()));
        self
    }

    /// Restrict this group to a specific guild.
    pub fn guild_id(mut self, id: GuildId) -> Self {
        self.guild_id = Some(id);
        self
    }

    /// Apply one shared cooldown to children without an explicit child cooldown.
    /// A child's own cooldown takes precedence; invocations never consume two buckets.
    pub fn cooldown(mut self, cooldown: Cooldown) -> Self {
        self.cooldown = Some(Arc::new(cooldown));
        self
    }

    /// Add a sub-command to this group.
    pub fn add_command(&mut self, cmd: SlashCommand) -> Result<()> {
        if self.commands.contains_key(&cmd.name) {
            return Err(RegistrationError::DuplicateCommand {
                name: format!("{} {}", self.name, cmd.name),
            }
            .into());
        }
        if self.commands.len() >= 25 {
            return Err(Error::other(
                "a slash group can contain at most 25 subcommands",
            ));
        }
        self.commands.insert(cmd.name.clone(), cmd);
        Ok(())
    }

    pub(crate) fn set_cog_owner(&mut self, owner: Option<Arc<str>>) {
        for command in self.commands.values_mut() {
            command.cog_owner = owner.clone();
        }
    }

    pub(crate) fn remove_cog_entries(&mut self, name: &str) -> bool {
        self.commands
            .retain(|_, command| command.cog_owner.as_deref() != Some(name));
        !self.commands.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.commands.is_empty() {
            return Err(Error::other(format!(
                "slash group '{}' needs at least one child",
                self.name
            )));
        }
        for child in self.commands.values() {
            if child.guild_id.is_some() && child.guild_id != self.guild_id {
                return Err(Error::other(format!(
                    "slash child '{} {}' cannot override the group's guild scope",
                    self.name, child.name
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn create_command(&self) -> CreateCommand {
        let mut children: Vec<_> = self.commands.values().collect();
        children.sort_by(|a, b| a.name.cmp(&b.name));
        let options = children
            .into_iter()
            .map(|child| {
                let mut option = CreateCommandOption::new(
                    CommandOptionType::SubCommand,
                    &child.name,
                    &child.description,
                )
                .set_sub_options(child.create_options());
                for (locale, name) in &child.name_localizations {
                    option = option.name_localized(locale, name);
                }
                for (locale, description) in &child.description_localizations {
                    option = option.description_localized(locale, description);
                }
                option
            })
            .collect();
        let mut command = CreateCommand::new(&self.name)
            .description(&self.description)
            .set_options(options);
        for (locale, name) in &self.name_localizations {
            command = command.name_localized(locale, name);
        }
        for (locale, description) in &self.description_localizations {
            command = command.description_localized(locale, description);
        }
        command
    }

    /// Flatten only a valid, single SubCommand node; resolved data is untouched.
    pub(crate) fn route(&self, data: &mut CommandData) -> Result<SlashCommand> {
        self.route_partial(data, false)
    }

    pub(crate) fn route_partial(
        &self,
        data: &mut CommandData,
        autocomplete: bool,
    ) -> Result<SlashCommand> {
        let [option] = data.options.as_slice() else {
            return Err(route_error(
                &self.name,
                "group requires exactly one subcommand",
            ));
        };
        let CommandDataOptionValue::SubCommand(options) = &option.value else {
            return Err(route_error(&self.name, "group expects a SubCommand option"));
        };
        let mut child = self.get_command(&option.name).cloned().ok_or_else(|| {
            route_error(&self.name, format!("unknown subcommand '{}'", option.name))
        })?;
        if options.iter().any(|option| {
            matches!(
                option.value,
                CommandDataOptionValue::SubCommand(_) | CommandDataOptionValue::SubCommandGroup(_)
            ) || !autocomplete
                && matches!(option.value, CommandDataOptionValue::Autocomplete { .. })
        }) {
            return Err(route_error(
                &self.name,
                "nested or autocomplete options are not valid subcommand arguments",
            ));
        }
        let name = format!("{} {}", self.name, child.name);
        let options = options.clone();
        if child.cooldown.is_none() {
            child.cooldown = self.cooldown.clone();
        }
        data.options = options;
        data.name = name;
        Ok(child)
    }

    /// Look up a sub-command by name.
    pub fn get_command(&self, name: &str) -> Option<&SlashCommand> {
        self.commands.get(name)
    }

    pub(crate) fn share_hybrid_cooldowns(
        &mut self,
        pool: &crate::ext::commands::cooldown::HybridCooldowns,
    ) {
        for command in self.commands.values_mut() {
            pool.share(&mut command.cooldown);
        }
    }

    pub(crate) fn share_hybrid_limiters(
        &mut self,
        pool: &crate::ext::commands::concurrency::HybridLimiters,
    ) {
        for command in self.commands.values_mut() {
            pool.share(&command.max_concurrency, &mut command.concurrency_limiter);
        }
    }

    /// Iterate over all sub-commands.
    pub fn commands(&self) -> impl Iterator<Item = &SlashCommand> {
        self.commands.values()
    }
}
