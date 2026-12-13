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
    subgroups: HashMap<String, SlashCommandGroup>,
    pub(crate) availability: super::CommandAvailability,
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
            subgroups: HashMap::new(),
            availability: super::CommandAvailability::default(),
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
        if self.commands.contains_key(&cmd.name) || self.subgroups.contains_key(&cmd.name) {
            return Err(RegistrationError::DuplicateCommand {
                name: format!("{} {}", self.name, cmd.name),
            }
            .into());
        }
        if self.commands.len() + self.subgroups.len() >= 25 {
            return Err(Error::other(
                "a slash group can contain at most 25 subcommands",
            ));
        }
        self.commands.insert(cmd.name.clone(), cmd);
        Ok(())
    }

    /// Add a subcommand group. Discord supports exactly one subgroup level.
    /// A subgroup must have leaves, no further groups, and the same guild scope.
    pub fn add_group(&mut self, group: SlashCommandGroup) -> Result<()> {
        if self.commands.contains_key(&group.name) || self.subgroups.contains_key(&group.name) {
            return Err(RegistrationError::DuplicateCommand {
                name: format!("{} {}", self.name, group.name),
            }
            .into());
        }
        if self.commands.len() + self.subgroups.len() >= 25 || !group.subgroups.is_empty() {
            return Err(Error::other(
                "slash groups allow at most 25 children and one subgroup level",
            ));
        }
        group.validate()?;
        if group.guild_id.is_some() && group.guild_id != self.guild_id {
            return Err(Error::other(
                "subgroup cannot override the parent guild scope",
            ));
        }
        self.subgroups.insert(group.name.clone(), group);
        Ok(())
    }

    /// Look up a directly registered subgroup.
    pub fn get_group(&self, name: &str) -> Option<&SlashCommandGroup> {
        self.subgroups.get(name)
    }

    /// Iterate over direct subgroups, in unspecified order.
    pub fn groups(&self) -> impl Iterator<Item = &SlashCommandGroup> {
        self.subgroups.values()
    }

    /// Set interaction surfaces for this top-level command (global sync only).
    pub fn contexts(mut self, contexts: Vec<super::InteractionContext>) -> Self {
        self.availability.contexts = Some(contexts);
        self
    }

    /// Set guild/user installation types for this top-level command.
    pub fn installation_types(mut self, types: Vec<super::InstallationContext>) -> Self {
        self.availability.installations = Some(types);
        self
    }

    pub(crate) fn set_cog_owner(&mut self, owner: Option<Arc<str>>) {
        for command in self.commands.values_mut() {
            command.cog_owner = owner.clone();
        }
        for group in self.subgroups.values_mut() {
            group.set_cog_owner(owner.clone());
        }
    }

    pub(crate) fn remove_cog_entries(&mut self, name: &str) -> bool {
        self.commands
            .retain(|_, command| command.cog_owner.as_deref() != Some(name));
        self.subgroups
            .retain(|_, group| group.remove_cog_entries(name));
        !self.commands.is_empty() || !self.subgroups.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.commands.is_empty() && self.subgroups.is_empty() {
            return Err(Error::other(format!(
                "slash group '{}' needs at least one child",
                self.name
            )));
        }
        self.availability.validate()?;
        for group in self.subgroups.values() {
            if group.guild_id.is_some() && group.guild_id != self.guild_id {
                return Err(Error::other(
                    "subgroup cannot override the parent guild scope",
                ));
            }
            if !group.subgroups.is_empty() {
                return Err(Error::other("slash subgroup nesting exceeds Discord limit"));
            }
            group.validate()?;
        }
        for child in self.commands.values() {
            child.availability.validate()?;
            if child.guild_id.is_some() && child.guild_id != self.guild_id {
                return Err(Error::other(format!(
                    "slash child '{} {}' cannot override the group's guild scope",
                    self.name, child.name
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn translate_children(&mut self, catalog: &super::Translator, path: &str) {
        for command in self.commands.values_mut() {
            let child_path = format!("{path}.{}", command.name);
            catalog.command(command, &child_path);
        }
        for group in self.subgroups.values_mut() {
            let child_path = format!("{path}.{}", group.name);
            catalog.group(group, &child_path);
        }
    }

    pub(crate) fn create_command(&self) -> CreateCommand {
        let mut children: Vec<_> = self.commands.values().collect();
        children.sort_by(|a, b| a.name.cmp(&b.name));
        let mut options: Vec<_> = children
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
        for group in self.subgroups.values() {
            let mut leaves: Vec<_> = group.commands.values().collect();
            leaves.sort_by(|a, b| a.name.cmp(&b.name));
            let leaves: Vec<_> = leaves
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
            let mut option = CreateCommandOption::new(
                CommandOptionType::SubCommandGroup,
                &group.name,
                &group.description,
            )
            .set_sub_options(leaves);
            for (locale, name) in &group.name_localizations {
                option = option.name_localized(locale, name);
            }
            for (locale, description) in &group.description_localizations {
                option = option.description_localized(locale, description);
            }
            options.push(option);
        }
        options.sort_by_key(|option| {
            serde_json::to_value(option)
                .ok()
                .and_then(|v| v["name"].as_str().map(str::to_owned))
        });
        let mut command = CreateCommand::new(&self.name)
            .description(&self.description)
            .set_options(options);
        for (locale, name) in &self.name_localizations {
            command = command.name_localized(locale, name);
        }
        for (locale, description) in &self.description_localizations {
            command = command.description_localized(locale, description);
        }
        self.availability.apply(command)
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
        if let CommandDataOptionValue::SubCommandGroup(options) = &option.value {
            let group = self
                .subgroups
                .get(&option.name)
                .ok_or_else(|| route_error(&self.name, "unknown subgroup"))?;
            let mut nested = data.clone();
            nested.name = group.name.clone();
            nested.options = options.clone();
            let mut child = group.route_partial(&mut nested, autocomplete)?;
            if child.cooldown.is_none() {
                child.cooldown = self.cooldown.clone();
            }
            data.name = format!("{} {}", self.name, nested.name);
            data.options = nested.options;
            return Ok(child);
        }
        let CommandDataOptionValue::SubCommand(options) = &option.value else {
            return Err(route_error(&self.name, "group expects a SubCommand option"));
        };
        let mut child = self.commands.get(&option.name).cloned().ok_or_else(|| {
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
        if let Some((group, leaf)) = name.split_once(' ') {
            return self.subgroups.get(group)?.get_command(leaf);
        }
        self.commands.get(name)
    }

    pub(crate) fn share_hybrid_cooldowns(
        &mut self,
        pool: &crate::ext::commands::cooldown::HybridCooldowns,
    ) {
        for command in self.commands.values_mut() {
            pool.share(&mut command.cooldown);
        }
        for group in self.subgroups.values_mut() {
            group.share_hybrid_cooldowns(pool);
        }
    }

    pub(crate) fn share_hybrid_limiters(
        &mut self,
        pool: &crate::ext::commands::concurrency::HybridLimiters,
    ) {
        for command in self.commands.values_mut() {
            pool.share(&command.max_concurrency, &mut command.concurrency_limiter);
        }
        for group in self.subgroups.values_mut() {
            group.share_hybrid_limiters(pool);
        }
    }

    /// Iterate over all sub-commands.
    pub fn commands(&self) -> impl Iterator<Item = &SlashCommand> {
        self.commands.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serenity::json::{from_value, json, to_value};

    fn subgroup() -> SlashCommandGroup {
        let mut group = SlashCommandGroup::new("inner", "Inner group");
        group
            .add_command(
                SlashCommand::builder("ping", "Ping", Arc::new(|_| Box::pin(async { Ok(()) })))
                    .build(),
            )
            .unwrap();
        group
    }

    #[test]
    fn parent_scope_change_cannot_leave_a_subgroup_in_another_guild() {
        let original = GuildId::new(1);
        let mut root = SlashCommandGroup::new("root", "Root group").guild_id(original);
        root.add_group(subgroup().guild_id(original)).unwrap();
        assert!(root.validate().is_ok());
        let changed = root.guild_id(GuildId::new(2));
        assert!(changed.validate().is_err());
    }

    #[test]
    fn direct_subcommand_payload_cannot_use_an_inspection_qualified_name() {
        let mut root = SlashCommandGroup::new("root", "Root group");
        root.add_group(subgroup()).unwrap();
        assert!(root.get_command("inner ping").is_some());
        let mut data = from_value(json!({
            "id":"1", "type":1, "name":"root",
            "options":[{"name":"inner ping", "type":1, "options":[]}]
        }))
        .unwrap();
        let before = to_value(&data).unwrap();
        assert!(root.route(&mut data).is_err());
        assert_eq!(to_value(&data).unwrap(), before);
    }
}
