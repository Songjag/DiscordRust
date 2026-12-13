//! Registry, routing and sync definitions for application commands.
//!
//! Both the bot dispatcher and standalone [`CommandTree::sync`] use these
//! definitions, including typed arguments and group children.
use std::collections::{BTreeMap, HashMap};

use serenity::builder::CreateCommand;
use serenity::model::application::{CommandData, CommandDataOptionValue, CommandType};

use crate::app_commands::command::SlashCommand;
use crate::app_commands::context_menu::{ContextMenuCommand, ContextMenuKind};
use crate::app_commands::group::{route_error, SlashCommandGroup};
use crate::error::{ApiError, Error, RegistrationError, Result};
use crate::http::Http;
use crate::model::GuildId;

type Definitions = BTreeMap<(String, Option<ContextMenuKind>), CreateCommand>;
type Menus = HashMap<(String, ContextMenuKind), ContextMenuCommand>;

/// One application-command registration scope: the global scope, or a
/// single guild's scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandScope {
    /// Commands available in every guild (and DMs); changes may take
    /// up to an hour to propagate.
    Global,
    /// Commands registered in one guild only; changes are immediate.
    Guild(GuildId),
}

/// Application-command registry, analogous to `discord.app_commands.CommandTree`.
#[derive(Debug, Default, Clone)]
pub struct CommandTree {
    pub(crate) registration_owner: Option<std::sync::Arc<str>>,
    translator: Option<super::Translator>,
    global_commands: HashMap<String, SlashCommand>,
    guild_commands: HashMap<GuildId, HashMap<String, SlashCommand>>,
    global_groups: HashMap<String, SlashCommandGroup>,
    menus: HashMap<Option<GuildId>, Menus>,
    guild_groups: HashMap<GuildId, HashMap<String, SlashCommandGroup>>,
}

fn duplicate(name: impl Into<String>) -> Error {
    RegistrationError::DuplicateCommand { name: name.into() }.into()
}

impl CommandTree {
    /// Create an empty application-command registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Install or replace the catalog applied to metadata clones at each sync.
    /// Static per-locale declarations take priority; registrations are not mutated.
    pub fn set_translator(&mut self, translator: super::Translator) {
        self.translator = Some(translator);
    }

    /// Remove the dynamic catalog; static attributes remain in use.
    pub fn clear_translator(&mut self) {
        self.translator = None;
    }

    /// Register a standalone command; a group cannot use the same name/scope.
    pub fn add_command(&mut self, mut cmd: SlashCommand) -> Result<()> {
        cmd.availability.validate()?;
        if self.contains_name(cmd.guild_id, &cmd.name) {
            return Err(duplicate(cmd.name));
        }
        cmd.cog_owner = self.registration_owner.clone();
        if let Some(guild) = cmd.guild_id {
            self.guild_commands
                .entry(guild)
                .or_default()
                .insert(cmd.name.clone(), cmd);
        } else {
            self.global_commands.insert(cmd.name.clone(), cmd);
        }
        Ok(())
    }

    /// Register a slash group, optionally containing one level of subgroups.
    pub fn add_group(&mut self, mut group: SlashCommandGroup) -> Result<()> {
        if self.contains_name(group.guild_id, &group.name) {
            return Err(duplicate(group.name));
        }
        group.validate()?;
        group.set_cog_owner(self.registration_owner.clone());
        if let Some(guild) = group.guild_id {
            self.guild_groups
                .entry(guild)
                .or_default()
                .insert(group.name.clone(), group);
        } else {
            self.global_groups.insert(group.name.clone(), group);
        }
        Ok(())
    }

    /// Register a user or message menu in its own command-type namespace.
    pub fn add_context_menu(&mut self, mut menu: ContextMenuCommand) -> Result<()> {
        menu.availability.validate()?;
        menu.cog_owner = self.registration_owner.clone();
        let key = (menu.name.clone(), menu.kind);
        match self.menus.entry(menu.guild_id).or_default().entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => Err(duplicate(&entry.key().0)),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(menu);
                Ok(())
            }
        }
    }

    /// Register a child in an existing group (including from a cog).
    pub fn add_group_command(
        &mut self,
        scope: Option<GuildId>,
        group: &str,
        mut command: SlashCommand,
    ) -> Result<()> {
        let group = match scope {
            Some(guild) => self
                .guild_groups
                .get_mut(&guild)
                .and_then(|groups| groups.get_mut(group)),
            None => self.global_groups.get_mut(group),
        }
        .ok_or_else(|| Error::other(format!("unknown slash group: {group}")))?;
        if command.guild_id.is_some() && command.guild_id != scope {
            return Err(Error::other(
                "slash child cannot override group's guild scope",
            ));
        }
        command.cog_owner = self.registration_owner.clone();
        group.add_command(command)
    }

    pub(crate) fn remove_cog_entries(&mut self, name: &str) {
        self.global_commands
            .retain(|_, cmd| cmd.cog_owner.as_deref() != Some(name));
        self.global_groups
            .retain(|_, group| group.remove_cog_entries(name));
        // Keep empty guild maps so synchronization sends an empty replacement.
        for commands in self.guild_commands.values_mut() {
            commands.retain(|_, cmd| cmd.cog_owner.as_deref() != Some(name));
        }
        for groups in self.guild_groups.values_mut() {
            groups.retain(|_, group| group.remove_cog_entries(name));
        }
        for menus in self.menus.values_mut() {
            menus.retain(|_, menu| menu.cog_owner.as_deref() != Some(name));
        }
    }

    pub(crate) fn context_menu(
        &self,
        guild: Option<GuildId>,
        data: &CommandData,
    ) -> Option<&ContextMenuCommand> {
        let kind = match data.kind {
            CommandType::User => ContextMenuKind::User,
            CommandType::Message => ContextMenuKind::Message,
            _ => return None,
        };
        let key = (data.name.clone(), kind);
        let find = |scope| self.menus.get(&scope)?.get(&key);
        guild.and_then(|id| find(Some(id))).or_else(|| find(None))
    }

    fn contains_name(&self, guild: Option<GuildId>, name: &str) -> bool {
        match guild {
            Some(guild) => {
                self.get_guild_command(guild, name).is_some()
                    || self.get_guild_group(guild, name).is_some()
            }
            None => self.get_command(name).is_some() || self.get_group(name).is_some(),
        }
    }

    /// Remove a standalone global slash command by name, leaving other scopes unchanged.
    pub fn remove_command(&mut self, name: &str) -> Option<SlashCommand> {
        self.global_commands.remove(name)
    }
    /// Find a standalone global slash command by its registered name.
    pub fn get_command(&self, name: &str) -> Option<&SlashCommand> {
        self.global_commands.get(name)
    }
    /// Find a standalone command in exactly this guild's scope, without global fallback.
    pub fn get_guild_command(&self, guild: GuildId, name: &str) -> Option<&SlashCommand> {
        self.guild_commands.get(&guild)?.get(name)
    }
    /// Find a global slash-command group by name.
    pub fn get_group(&self, name: &str) -> Option<&SlashCommandGroup> {
        self.global_groups.get(name)
    }
    /// Find a slash-command group in exactly this guild's scope, without global fallback.
    pub fn get_guild_group(&self, guild: GuildId, name: &str) -> Option<&SlashCommandGroup> {
        self.guild_groups.get(&guild)?.get(name)
    }
    pub(crate) fn command_infos(&self) -> Vec<crate::ext::commands::CommandInfo> {
        use crate::ext::commands::{CommandInfo, CommandKind};
        let mut infos = Vec::new();
        for (scope, commands) in std::iter::once((None, &self.global_commands)).chain(
            self.guild_commands
                .iter()
                .map(|(guild, commands)| (Some(*guild), commands)),
        ) {
            for cmd in commands.values() {
                infos.push(CommandInfo {
                    name: cmd.name.clone(),
                    kind: CommandKind::Slash,
                    description: Some(cmd.description.clone()),
                    aliases: vec![],
                    guild_id: scope,
                });
            }
        }
        for (scope, groups) in std::iter::once((None, &self.global_groups)).chain(
            self.guild_groups
                .iter()
                .map(|(guild, groups)| (Some(*guild), groups)),
        ) {
            for group in groups.values() {
                infos.push(CommandInfo {
                    name: group.name.clone(),
                    kind: CommandKind::SlashGroup,
                    description: Some(group.description.clone()),
                    aliases: vec![],
                    guild_id: scope,
                });
                for subgroup in group.groups() {
                    infos.push(CommandInfo {
                        name: format!("{} {}", group.name, subgroup.name),
                        kind: CommandKind::SlashGroup,
                        description: Some(subgroup.description.clone()),
                        aliases: vec![],
                        guild_id: scope,
                    });
                    for cmd in subgroup.commands() {
                        infos.push(CommandInfo {
                            name: format!("{} {} {}", group.name, subgroup.name, cmd.name),
                            kind: CommandKind::Slash,
                            description: Some(cmd.description.clone()),
                            aliases: vec![],
                            guild_id: scope,
                        });
                    }
                }
                for cmd in group.commands() {
                    infos.push(CommandInfo {
                        name: format!("{} {}", group.name, cmd.name),
                        kind: CommandKind::Slash,
                        description: Some(cmd.description.clone()),
                        aliases: vec![],
                        guild_id: scope,
                    });
                }
            }
        }
        for (scope, menus) in &self.menus {
            for menu in menus.values() {
                infos.push(CommandInfo {
                    name: menu.name.clone(),
                    kind: match menu.kind {
                        ContextMenuKind::User => CommandKind::UserContextMenu,
                        ContextMenuKind::Message => CommandKind::MessageContextMenu,
                    },
                    description: None,
                    aliases: vec![],
                    guild_id: *scope,
                });
            }
        }
        infos
    }

    /// Iterate over standalone global slash commands in unspecified order.
    pub fn global_commands(&self) -> impl Iterator<Item = &SlashCommand> {
        self.global_commands.values()
    }
    /// Iterate over global slash-command groups in unspecified order.
    pub fn global_groups(&self) -> impl Iterator<Item = &SlashCommandGroup> {
        self.global_groups.values()
    }

    /// Select a leaf command, flattening a group node without discarding resolved data.
    /// Guild-scoped top-level registrations take precedence as one whole command.
    pub(crate) fn route(
        &self,
        guild: Option<GuildId>,
        data: &mut CommandData,
    ) -> Result<SlashCommand> {
        self.route_partial(guild, data, false)
    }

    pub(crate) fn route_partial(
        &self,
        guild: Option<GuildId>,
        data: &mut CommandData,
        autocomplete: bool,
    ) -> Result<SlashCommand> {
        if data.kind != CommandType::ChatInput {
            return Err(route_error(&data.name, "expected a chat-input command"));
        }
        let scope = guild.filter(|guild| self.contains_name(Some(*guild), &data.name));
        let group = match scope {
            Some(guild) => self.get_guild_group(guild, &data.name),
            None => self.get_group(&data.name),
        };
        if let Some(group) = group {
            return if autocomplete {
                group.route_partial(data, true)
            } else {
                group.route(data)
            };
        }
        let command = match scope {
            Some(guild) => self.get_guild_command(guild, &data.name),
            None => self.get_command(&data.name),
        }
        .cloned()
        .ok_or_else(|| route_error(&data.name, "unknown slash command"))?;
        if data.options.iter().any(|option| {
            matches!(
                option.value,
                CommandDataOptionValue::SubCommand(_) | CommandDataOptionValue::SubCommandGroup(_)
            ) || !autocomplete
                && matches!(option.value, CommandDataOptionValue::Autocomplete { .. })
        }) {
            return Err(route_error(
                &data.name,
                "standalone slash command cannot receive subcommand/autocomplete options",
            ));
        }
        Ok(command)
    }

    fn definitions(&self, guild: Option<GuildId>) -> Definitions {
        self.definitions_for(guild, guild.is_none())
    }

    fn definitions_for(&self, guild: Option<GuildId>, global_endpoint: bool) -> Definitions {
        let mut definitions = Definitions::new();
        match guild {
            Some(guild) => {
                if let Some(commands) = self.guild_commands.get(&guild) {
                    definitions.extend(commands.values().map(|command| {
                        ((command.name.clone(), None), {
                            let mut command = command.clone();
                            if let Some(catalog) = &self.translator {
                                let path = command.name.clone();
                                catalog.command(&mut command, &path);
                            }
                            if !global_endpoint {
                                command.availability = super::CommandAvailability::default();
                            }
                            command.create_command()
                        })
                    }));
                }
                if let Some(groups) = self.guild_groups.get(&guild) {
                    definitions.extend(groups.values().map(|group| {
                        ((group.name.clone(), None), {
                            let mut group = group.clone();
                            if let Some(catalog) = &self.translator {
                                let path = group.name.clone();
                                catalog.group(&mut group, &path);
                            }
                            if !global_endpoint {
                                group.availability = super::CommandAvailability::default();
                            }
                            group.create_command()
                        })
                    }));
                }
            }
            None => {
                definitions.extend(self.global_commands.values().map(|command| {
                    ((command.name.clone(), None), {
                        let mut command = command.clone();
                        if let Some(catalog) = &self.translator {
                            let path = command.name.clone();
                            catalog.command(&mut command, &path);
                        }
                        if !global_endpoint {
                            command.availability = super::CommandAvailability::default();
                        }
                        command.create_command()
                    })
                }));
                definitions.extend(self.global_groups.values().map(|group| {
                    ((group.name.clone(), None), {
                        let mut group = group.clone();
                        if let Some(catalog) = &self.translator {
                            let path = group.name.clone();
                            catalog.group(&mut group, &path);
                        }
                        if !global_endpoint {
                            group.availability = super::CommandAvailability::default();
                        }
                        group.create_command()
                    })
                }));
            }
        }
        if let Some(menus) = self.menus.get(&guild) {
            definitions.extend(menus.values().map(|menu| {
                ((menu.name.clone(), Some(menu.kind)), {
                    let mut menu = menu.clone();
                    if let Some(catalog) = &self.translator {
                        catalog.fill(&format!("{}.name", menu.name), &mut menu.name_localizations);
                    }
                    if !global_endpoint {
                        menu.availability = super::CommandAvailability::default();
                    }
                    menu.create_command()
                })
            }));
        }
        definitions
    }

    /// Build exactly one replacement per target, merging projected global definitions
    /// with that guild's own registrations. Reject collisions before any HTTP request.
    pub(crate) fn sync_plan(
        &self,
        guild_sync: Option<GuildId>,
    ) -> Result<BTreeMap<Option<GuildId>, Vec<CreateCommand>>> {
        let mut targets = BTreeMap::new();
        targets.insert(guild_sync, self.definitions_for(None, guild_sync.is_none()));
        for guild in self
            .guild_commands
            .keys()
            .chain(self.guild_groups.keys())
            .chain(self.menus.keys().flatten())
        {
            targets.entry(Some(*guild)).or_insert_with(Definitions::new);
        }
        for (target, definitions) in &mut targets {
            if let Some(guild) = target {
                for (name, definition) in self.definitions(Some(*guild)) {
                    if definitions.contains_key(&name) {
                        return Err(duplicate(format!(
                            "{} (global/guild_sync collision in guild {guild})",
                            name.0
                        )));
                    }
                    definitions.insert(name, definition);
                }
            }
        }
        Ok(targets
            .into_iter()
            .map(|(target, definitions)| (target, definitions.into_values().collect()))
            .collect())
    }

    /// Replace commands in one scope. `Some(guild)` syncs that guild's explicit
    /// registrations only; global-to-dev-guild projection belongs to `Bot::guild_sync`.
    pub async fn sync(&self, http: &Http, guild: Option<GuildId>) -> Result<()> {
        let definitions: Vec<_> = self.definitions(guild).into_values().collect();
        if let Some(guild) = guild {
            guild
                .set_commands(http.serenity(), definitions)
                .await
                .map_err(ApiError)?;
        } else {
            serenity::model::application::Command::set_global_commands(
                http.serenity(),
                definitions,
            )
            .await
            .map_err(ApiError)?;
        }
        Ok(())
    }

    /// Execute the full sync plan: replace the global scope (or, when
    /// `guild_sync` is set, that guild with the global definitions
    /// projected into it) plus every guild that has explicit
    /// registrations. Returns the `(scope, command count)` pairs that
    /// were written, for logging. This is the same operation the bot
    /// performs on ready; it is public so maintenance tools and admin
    /// commands can re-sync without restarting the bot.
    pub async fn sync_all(
        &self,
        http: &Http,
        guild_sync: Option<GuildId>,
    ) -> Result<Vec<(Option<GuildId>, usize)>> {
        let plan = self.sync_plan(guild_sync)?;
        let mut written = Vec::with_capacity(plan.len());
        for (target, definitions) in plan {
            let count = definitions.len();
            match target {
                Some(guild) => {
                    guild
                        .set_commands(http.serenity(), definitions)
                        .await
                        .map_err(ApiError)?;
                }
                None => {
                    serenity::model::application::Command::set_global_commands(
                        http.serenity(),
                        definitions,
                    )
                    .await
                    .map_err(ApiError)?;
                }
            }
            written.push((target, count));
        }
        Ok(written)
    }

    /// Delete every application command in one scope by replacing it
    /// with an empty list. Destructive and explicit: nothing in the
    /// framework calls this automatically.
    pub async fn clear_commands(http: &Http, scope: CommandScope) -> Result<()> {
        let empty: Vec<CreateCommand> = Vec::new();
        match scope {
            CommandScope::Global => {
                serenity::model::application::Command::set_global_commands(http.serenity(), empty)
                    .await
                    .map_err(ApiError)?;
            }
            CommandScope::Guild(guild) => {
                guild
                    .set_commands(http.serenity(), empty)
                    .await
                    .map_err(ApiError)?;
            }
        }
        Ok(())
    }

    /// Delete commands from the global scope and, when `guild_sync`
    /// is set, from that guild as well — the cleanup counterpart of a
    /// guild-sync setup, where stale registrations are exactly what
    /// needs removing. Guilds the bot merely sits in are NOT touched.
    /// Returns the scopes that were cleared.
    pub async fn clear_all(http: &Http, guild_sync: Option<GuildId>) -> Result<Vec<CommandScope>> {
        let targets = clear_targets(guild_sync);
        for scope in &targets {
            Self::clear_commands(http, *scope).await?;
        }
        Ok(targets)
    }
}

/// Scopes cleared by [`CommandTree::clear_all`]: always the global
/// scope, plus the guild-sync guild when one is configured.
fn clear_targets(guild_sync: Option<GuildId>) -> Vec<CommandScope> {
    let mut targets = vec![CommandScope::Global];
    if let Some(guild) = guild_sync {
        targets.push(CommandScope::Guild(guild));
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_commands::SlashParameter;
    use crate::ext::commands::Cooldown;
    use serenity::json::{from_value, json, to_value, Value};
    use std::sync::Arc;

    #[test]
    fn translator_syncs_commands_options_choices_with_static_priority_and_fallback() {
        let command = SlashCommand::builder(
            "pick",
            "Choose a fruit",
            Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .name_localized("vi", "static-pick")
        .option(
            SlashParameter::new::<String>("fruit", "Fruit")
                .string_choice("Apple", "apple")
                .choice_localized("Apple", "vi", "Static apple"),
        )
        .build();
        let mut tree = CommandTree::new();
        tree.add_command(command).unwrap();
        let catalog = super::super::Translator::from_json(r#"{
            "vi":{"pick.name":"dynamic-pick","pick.description":"Chọn quả","pick.fruit.name":"qua","pick.fruit.choices.Apple.name":"Dynamic apple"},
            "fr":{"pick.name":"choisir","pick.fruit.choices.Apple.name":"Pomme"}
        }"#).unwrap();
        tree.set_translator(catalog);
        let plan = tree.sync_plan(None).unwrap();
        let wire = to_value(&plan[&None][0]).unwrap();
        assert_eq!(wire["name"], "pick");
        assert_eq!(wire["name_localizations"]["vi"], "static-pick");
        assert_eq!(wire["name_localizations"]["fr"], "choisir");
        assert_eq!(wire["description_localizations"]["vi"], "Chọn quả");
        assert_eq!(wire["options"][0]["description"], "Fruit");
        assert_eq!(wire["options"][0]["name_localizations"]["vi"], "qua");
        assert_eq!(
            wire["options"][0]["choices"][0]["name_localizations"]["vi"],
            "Static apple"
        );
        assert_eq!(
            wire["options"][0]["choices"][0]["name_localizations"]["fr"],
            "Pomme"
        );
        assert!(tree
            .get_command("pick")
            .unwrap()
            .description_localizations
            .is_empty());
        tree.clear_translator();
        let plan = tree.sync_plan(None).unwrap();
        let wire = to_value(&plan[&None][0]).unwrap();
        assert!(wire["name_localizations"].get("fr").is_none());
        assert_eq!(wire["name_localizations"]["vi"], "static-pick");
    }

    #[test]
    fn translator_reaches_nested_groups_and_menus_on_guild_sync_too() {
        let mut root = SlashCommandGroup::new("root", "Root");
        root.add_group(group("nested")).unwrap();
        let mut tree = CommandTree::new();
        tree.add_group(root).unwrap();
        tree.add_context_menu(ContextMenuCommand::new(
            "Inspect",
            ContextMenuKind::User,
            Arc::new(|_| Box::pin(async { Ok(()) })),
        ))
        .unwrap();
        tree.set_translator(super::super::Translator::from_json(r#"{"vi":{
            "root.name":"goc","root.nested.description":"Nhóm con","root.nested.ping.name":"chao","Inspect.name":"Xem"
        }}"#).unwrap());
        let guild = GuildId::new(42);
        let plan = tree.sync_plan(Some(guild)).unwrap();
        let values: Vec<_> = plan[&Some(guild)]
            .iter()
            .map(|d| to_value(d).unwrap())
            .collect();
        let root = values.iter().find(|v| v["name"] == "root").unwrap();
        assert_eq!(root["name_localizations"]["vi"], "goc");
        assert_eq!(
            root["options"][0]["description_localizations"]["vi"],
            "Nhóm con"
        );
        assert_eq!(
            root["options"][0]["options"][0]["name_localizations"]["vi"],
            "chao"
        );
        assert!(values
            .iter()
            .any(|v| v["name_localizations"]["vi"] == "Xem"));
    }

    #[test]
    fn nested_group_sync_and_route_preserve_leaf_pipeline_and_resolved_data() {
        let mut child = leaf("echo");
        child
            .options
            .push(SlashParameter::new::<String>("text", "Text"));
        child
            .checks
            .push(crate::app_commands::checks::prelude::guild_only());
        child.cog_before_invoke = Some(Arc::new(|_| Box::pin(async { Ok(()) })));
        child.cog_after_invoke = Some(Arc::new(|_, _| Box::pin(async { Ok(()) })));
        child.error_handler = Some(Arc::new(|_, _| Box::pin(async { Ok(()) })));
        let callback = child.callback.clone();
        let mut nested = SlashCommandGroup::new("nested", "Nested")
            .cooldown(Cooldown::parse("1/60, per = user").unwrap());
        let cooldown = nested.cooldown.clone().unwrap();
        nested.add_command(child).unwrap();
        let mut root = SlashCommandGroup::new("root", "Root");
        root.add_group(nested).unwrap();
        let mut tree = CommandTree::new();
        tree.add_group(root).unwrap();
        let sync = tree.sync_plan(None).unwrap();
        let wire = to_value(&sync[&None][0]).unwrap();
        assert_eq!(wire["options"][0]["type"], 2);
        assert_eq!(wire["options"][0]["name"], "nested");
        assert_eq!(wire["options"][0]["options"][0]["type"], 1);
        assert_eq!(
            wire["options"][0]["options"][0]["options"][0]["name"],
            "text"
        );
        let mut data = payload(
            "root",
            json!([{"name":"nested","type":2,"options":[
                {"name":"echo","type":1,"options":[{"name":"text","type":3,"value":"hello"}]}
            ]}]),
        );
        let resolved = to_value(&data.resolved).unwrap();
        let leaf = tree.route(None, &mut data).unwrap();
        assert_eq!(data.name, "root nested echo");
        assert_eq!(
            data.options[0].value,
            CommandDataOptionValue::String("hello".into())
        );
        assert_eq!(to_value(&data.resolved).unwrap(), resolved);
        assert!(Arc::ptr_eq(&leaf.callback, &callback));
        assert!(Arc::ptr_eq(leaf.cooldown.as_ref().unwrap(), &cooldown));
        assert_eq!(leaf.checks.len(), 1);
        assert!(
            leaf.cog_before_invoke.is_some()
                && leaf.cog_after_invoke.is_some()
                && leaf.error_handler.is_some()
        );
        assert!(tree
            .command_infos()
            .iter()
            .any(|c| c.name == "root nested echo"));
        assert!(tree
            .get_group("root")
            .unwrap()
            .get_command("nested echo")
            .is_some());
    }

    #[test]
    fn nested_groups_reject_duplicate_names_excess_depth_and_bad_payloads() {
        let mut nested = group("nested");
        let mut root = SlashCommandGroup::new("root", "Root");
        root.add_group(nested.clone()).unwrap();
        assert!(root.add_group(nested.clone()).is_err());
        assert!(root.add_command(leaf("nested")).is_err());
        nested.add_group(group("too-deep")).unwrap();
        assert!(SlashCommandGroup::new("root", "Root")
            .add_group(nested)
            .is_err());
        let mut tree = CommandTree::new();
        tree.add_group(root).unwrap();
        for options in [
            json!([{"name":"nested","type":1,"options":[]}]),
            json!([{"name":"nested","type":2,"options":[]}]),
            json!([{"name":"nested","type":2,"options":[{"name":"absent","type":1,"options":[]}]}]),
            json!([{"name":"nested","type":2,"options":[{"name":"ping","type":2,"options":[]}]}]),
        ] {
            let mut data = payload("root", options);
            let before = to_value(&data).unwrap();
            assert!(tree.route(None, &mut data).is_err());
            assert_eq!(to_value(data).unwrap(), before);
        }
    }

    #[test]
    fn every_context_and_installation_type_syncs_only_on_global_endpoints() {
        use crate::app_commands::{InstallationContext as Install, InteractionContext as Surface};
        for (surface, expected) in [
            (Surface::Guild, 0),
            (Surface::BotDm, 1),
            (Surface::PrivateChannel, 2),
        ] {
            let mut tree = CommandTree::new();
            let cmd = SlashCommand::builder(
                "surfaces",
                "Surfaces",
                Arc::new(|_| Box::pin(async { Ok(()) })),
            )
            .contexts(vec![surface])
            .installation_types(vec![Install::Guild, Install::User])
            .build();
            tree.add_command(cmd).unwrap();
            let global = tree.sync_plan(None).unwrap();
            let wire = to_value(&global[&None][0]).unwrap();
            assert_eq!(wire["contexts"], json!([expected]));
            assert_eq!(wire["integration_types"], json!([0, 1]));
            let guild = GuildId::new(42);
            let dev = tree.sync_plan(Some(guild)).unwrap();
            let wire = to_value(&dev[&Some(guild)][0]).unwrap();
            assert!(wire.get("contexts").is_none() && wire.get("integration_types").is_none());
        }
        let mut tree = CommandTree::new();
        assert!(tree
            .add_command(
                SlashCommand::builder("bad", "Bad", Arc::new(|_| Box::pin(async { Ok(()) })))
                    .contexts(vec![])
                    .build()
            )
            .is_err());
        let mut root = group("root")
            .contexts(vec![Surface::BotDm])
            .installation_types(vec![Install::Guild]);
        root.add_group(group("nested")).unwrap();
        tree.add_group(root).unwrap();
        let menu = ContextMenuCommand::new(
            "Inspect",
            ContextMenuKind::User,
            Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .contexts(vec![Surface::PrivateChannel])
        .installation_types(vec![Install::User]);
        tree.add_context_menu(menu).unwrap();
        let plan = tree.sync_plan(None).unwrap();
        let payloads: Vec<_> = plan[&None].iter().map(|v| to_value(v).unwrap()).collect();
        assert!(payloads
            .iter()
            .any(|v| v["name"] == "Inspect" && v["integration_types"] == json!([1])));
        assert!(payloads
            .iter()
            .any(|v| v["name"] == "root" && v["contexts"] == json!([1])));
    }

    #[test]
    fn clear_targets_cover_global_and_sync_guild() {
        assert_eq!(clear_targets(None), vec![CommandScope::Global]);
        let guild = GuildId::new(42);
        assert_eq!(
            clear_targets(Some(guild)),
            vec![CommandScope::Global, CommandScope::Guild(guild)]
        );
    }

    fn leaf(name: &str) -> SlashCommand {
        SlashCommand::builder(
            name,
            "Child command",
            Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .build()
    }
    fn group(name: &str) -> SlashCommandGroup {
        let mut group = SlashCommandGroup::new(name, "Group description");
        group.add_command(leaf("ping")).unwrap();
        group
    }
    fn payload(name: &str, options: Value) -> CommandData {
        from_value(json!({"id":"1", "name":name, "type":1, "options":options})).unwrap()
    }
    fn names(definitions: &[CreateCommand]) -> Vec<String> {
        definitions
            .iter()
            .map(|definition| {
                to_value(definition).unwrap()["name"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn menus_route_by_kind_and_sync_without_description_or_arguments() {
        let mut tree = CommandTree::new();
        let guild = GuildId::new(42);
        let menu = |kind| {
            ContextMenuCommand::new("Inspect", kind, Arc::new(|_| Box::pin(async { Ok(()) })))
        };
        tree.add_context_menu(menu(ContextMenuKind::User)).unwrap();
        tree.add_context_menu(menu(ContextMenuKind::Message).guild_id(guild))
            .unwrap();
        assert!(tree.add_context_menu(menu(ContextMenuKind::User)).is_err());

        let mut data: CommandData = from_value(json!({
            "id": "1", "name": "Inspect", "type": 2, "target_id": "9",
            "resolved": {"users": {"9": {"id":"9", "username":"selected", "discriminator":"0", "avatar":null}}}
        })).unwrap();
        assert_eq!(
            tree.context_menu(Some(guild), &data).unwrap().kind,
            ContextMenuKind::User
        );
        assert!(
            matches!(data.target(), Some(serenity::model::application::ResolvedTarget::User(user, _)) if user.id.get() == 9)
        );
        data.kind = CommandType::Message;
        assert!(tree.context_menu(None, &data).is_none());
        assert_eq!(
            tree.context_menu(Some(guild), &data).unwrap().kind,
            ContextMenuKind::Message
        );

        let plan = tree.sync_plan(Some(guild)).unwrap();
        let definitions = &plan[&Some(guild)];
        assert_eq!(definitions.len(), 2);
        for (definition, kind) in definitions.iter().zip([2, 3]) {
            let payload = to_value(definition).unwrap();
            assert_eq!(payload["type"], kind);
            assert!(payload.get("description").is_none());
            assert_eq!(payload["options"], json!([]));
        }
    }

    #[test]
    fn group_definition_contains_typed_child_options_in_both_scopes() {
        let mut tree = CommandTree::new();
        let child = SlashCommand::builder(
            "echo",
            "Echo child",
            Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .option(
            SlashParameter::new::<Option<i64>>("times", "Count")
                .min(1.0)
                .max(5.0),
        )
        .option(
            SlashParameter::new::<String>("message", "Text")
                .min(1.0)
                .max(100.0),
        )
        .build();
        let mut global = group("demo");
        global.add_command(child).unwrap();
        tree.add_group(global.clone()).unwrap();
        tree.add_group(global.guild_id(GuildId::new(99))).unwrap();
        for scope in [None, Some(GuildId::new(99))] {
            let definition =
                to_value(&tree.definitions(scope)[&("demo".to_owned(), None)]).unwrap();
            assert_eq!(definition["description"], "Group description");
            assert_eq!(definition["options"][0]["type"], 1);
            assert_eq!(definition["options"][0]["name"], "echo");
            let params = &definition["options"][0]["options"];
            assert_eq!(params[0]["name"], "message");
            assert_eq!(params[0]["type"], 3);
            assert_eq!(params[0]["min_length"], 1);
            assert_eq!(params[0]["max_length"], 100);
            assert_eq!(params[1]["name"], "times");
            assert_eq!(params[1]["type"], 4);
            assert_eq!(params[1]["required"], false);
            assert_eq!(params[1]["min_value"], 1.0);
            assert_eq!(params[1]["max_value"], 5.0);
        }
    }

    #[test]
    fn route_flattens_typed_arguments_keeps_resolved_and_child_hooks() {
        let mut tree = CommandTree::new();
        let mut child = leaf("echo");
        child
            .options
            .push(SlashParameter::new::<String>("message", "Text"));
        child
            .options
            .push(SlashParameter::new::<Option<i64>>("times", "Count"));
        child
            .checks
            .push(crate::app_commands::checks::prelude::guild_only());
        child.cog_check = Some(Arc::new(|_| Box::pin(async { Ok(()) })));
        child.cog_before_invoke = Some(Arc::new(|_| Box::pin(async { Ok(()) })));
        child.cog_after_invoke = Some(Arc::new(|_, _| Box::pin(async { Ok(()) })));
        child.cog_error = Some(Arc::new(|_, _| Box::pin(async { Ok(()) })));
        child.error_handler = Some(Arc::new(|_, _| Box::pin(async { Ok(()) })));
        let callback = child.callback.clone();
        let mut group = SlashCommandGroup::new("demo", "Demo")
            .cooldown(Cooldown::parse("1/60, per = user").unwrap());
        let cooldown = group.cooldown.clone().unwrap();
        group.add_command(child).unwrap();
        tree.add_group(group).unwrap();
        let mut data = payload(
            "demo",
            json!([{"name":"echo", "type":1, "options":[
                {"name":"times", "type":4, "value":3}, {"name":"message", "type":3, "value":"Hello"}
            ]}]),
        );
        let user = from_value(
            json!({"id":"10", "username":"selected", "discriminator":"0", "avatar":null}),
        )
        .unwrap();
        data.resolved
            .users
            .insert(crate::model::UserId::new(10), user);
        let resolved = to_value(&data.resolved).unwrap();
        let routed = tree.route(Some(GuildId::new(99)), &mut data).unwrap();
        assert_eq!(data.name, "demo echo");
        assert_eq!(data.options[0].value, CommandDataOptionValue::Integer(3));
        assert_eq!(
            data.options[1].value,
            CommandDataOptionValue::String("Hello".into())
        );
        assert_eq!(to_value(&data.resolved).unwrap(), resolved);
        assert_eq!(routed.options[0].name, "message");
        assert!(Arc::ptr_eq(&routed.callback, &callback));
        assert!(Arc::ptr_eq(routed.cooldown.as_ref().unwrap(), &cooldown));
        assert_eq!(routed.checks.len(), 1);
        assert!(routed.cog_check.is_some());
        assert!(routed.cog_before_invoke.is_some());
        assert!(routed.cog_after_invoke.is_some());
        assert!(routed.cog_error.is_some());
        assert!(routed.error_handler.is_some());
    }

    #[test]
    fn invalid_group_routes_are_not_silently_accepted_or_mutated() {
        let mut tree = CommandTree::new();
        tree.add_group(group("demo")).unwrap();
        for options in [
            json!([]),
            json!([{"name":"missing", "type":1, "options":[]}]),
            json!([{"name":"ping", "type":3, "value":"wrong"}]),
            json!([{"name":"ping", "type":2, "options":[]}]),
            json!([{"name":"ping", "type":1, "options":[]}, {"name":"ping", "type":1, "options":[]}]),
            json!([{"name":"ping", "type":1, "options":[{"name":"nested", "type":1, "options":[]}]}]),
            json!([{"name":"ping", "type":1, "options":[{"name":"text", "type":3, "value":"part", "focused":true}]}]),
        ] {
            let mut data = payload("demo", options);
            let before = to_value(&data).unwrap();
            assert!(tree.route(None, &mut data).is_err());
            assert_eq!(to_value(&data).unwrap(), before);
        }
        let mut unknown = payload("unknown", json!([]));
        assert!(tree.route(None, &mut unknown).is_err());
        let mut wrong_kind: CommandData =
            from_value(json!({"id":"1", "name":"demo", "type":2, "target_id":"10"})).unwrap();
        assert!(tree.route(None, &mut wrong_kind).is_err());
        tree.add_command(leaf("standalone")).unwrap();
        let mut nested = payload(
            "standalone",
            json!([{"name":"ping", "type":1, "options":[]}]),
        );
        assert!(tree.route(None, &mut nested).is_err());
    }

    #[test]
    fn guild_groups_route_in_scope_and_shadow_global_as_a_whole() {
        let guild = GuildId::new(99);
        let mut tree = CommandTree::new();
        tree.add_group(group("demo")).unwrap();
        let mut local = SlashCommandGroup::new("demo", "Local").guild_id(guild);
        local.add_command(leaf("local")).unwrap();
        tree.add_group(local).unwrap();
        let mut global = payload("demo", json!([{"name":"ping", "type":1, "options":[]}]));
        assert!(tree.route(None, &mut global).is_ok());
        let mut wrong_scope = payload("demo", json!([{"name":"local", "type":1, "options":[]}]));
        assert!(tree
            .route(Some(GuildId::new(100)), &mut wrong_scope)
            .is_err());
        let mut shadowed = payload("demo", json!([{"name":"ping", "type":1, "options":[]}]));
        assert!(tree.route(Some(guild), &mut shadowed).is_err());
        let mut local = payload("demo", json!([{"name":"local", "type":1, "options":[]}]));
        assert_eq!(tree.route(Some(guild), &mut local).unwrap().name, "local");
    }

    #[test]
    fn sync_plan_merges_dev_guild_once_without_erasing_global_demos() {
        let guild = GuildId::new(99);
        let other = GuildId::new(100);
        let mut tree = CommandTree::new();
        tree.add_command(leaf("echo")).unwrap();
        tree.add_group(group("demo")).unwrap();
        tree.add_group(group("local").guild_id(guild)).unwrap();
        tree.add_command(
            SlashCommand::builder(
                "private",
                "Local command",
                Arc::new(|_| Box::pin(async { Ok(()) })),
            )
            .guild_id(guild)
            .build(),
        )
        .unwrap();
        tree.add_group(group("other").guild_id(other)).unwrap();
        let global_plan = tree.sync_plan(None).unwrap();
        assert_eq!(global_plan.len(), 3);
        assert_eq!(names(&global_plan[&None]), ["demo", "echo"]);
        assert_eq!(names(&global_plan[&Some(guild)]), ["local", "private"]);
        let projected = tree.sync_plan(Some(guild)).unwrap();
        assert_eq!(projected.len(), 2);
        assert_eq!(
            names(&projected[&Some(guild)]),
            ["demo", "echo", "local", "private"]
        );
        assert_eq!(names(&projected[&Some(other)]), ["other"]);
        tree.add_group(group("echo").guild_id(guild)).unwrap();
        assert!(matches!(
            tree.sync_plan(Some(guild)),
            Err(Error::Registration(
                RegistrationError::DuplicateCommand { .. }
            ))
        ));
        assert!(tree.sync_plan(None).is_ok());
    }

    #[test]
    fn registration_rejects_duplicates_empty_groups_and_child_scope_overrides() {
        let mut tree = CommandTree::new();
        tree.add_group(group("demo")).unwrap();
        assert!(matches!(
            tree.add_command(leaf("demo")),
            Err(Error::Registration(
                RegistrationError::DuplicateCommand { .. }
            ))
        ));
        tree.add_command(leaf("echo")).unwrap();
        assert!(tree.add_group(group("echo")).is_err());
        assert!(tree.add_group(group("demo")).is_err());
        assert!(tree
            .add_group(SlashCommandGroup::new("empty", "Empty"))
            .is_err());
        let mut duplicate_child = group("child");
        assert!(duplicate_child.add_command(leaf("ping")).is_err());
        let mut scoped_child = leaf("scoped");
        scoped_child.guild_id = Some(GuildId::new(99));
        let mut invalid = group("invalid");
        invalid.add_command(scoped_child).unwrap();
        assert!(tree.add_group(invalid).is_err());
        let mut local = group("local").guild_id(GuildId::new(99));
        tree.add_group(local.clone()).unwrap();
        let mut same_name = leaf("local");
        same_name.guild_id = local.guild_id;
        assert!(tree.add_command(same_name).is_err());
        for index in 0..24 {
            local.add_command(leaf(&format!("child-{index}"))).unwrap();
        }
        assert!(local.add_command(leaf("overflow")).is_err());
    }

    #[tokio::test]
    async fn child_cooldown_overrides_shared_group_fallback_without_double_charge() {
        let shared = Cooldown::parse("1/60, per = user").unwrap();
        let mut group = group("demo").cooldown(shared);
        let mut child = leaf("custom");
        child.cooldown = Some(Arc::new(Cooldown::parse("1/60, per = user").unwrap()));
        let own = child.cooldown.clone().unwrap();
        let fallback = group.cooldown.clone().unwrap();
        group.add_command(child).unwrap();
        let mut data = payload("demo", json!([{"name":"custom", "type":1, "options":[]}]));
        let child = group.route(&mut data).unwrap();
        assert!(Arc::ptr_eq(child.cooldown.as_ref().unwrap(), &own));
        let user = crate::model::UserId::new(10);
        let channel = crate::model::ChannelId::new(20);
        child
            .cooldown
            .as_ref()
            .unwrap()
            .check(user, channel, None)
            .await
            .unwrap();
        assert!(own.check(user, channel, None).await.is_err());
        assert!(fallback.check(user, channel, None).await.is_ok());
    }
}

#[cfg(test)]
mod parity_tests {
    use super::*;
    use crate::app_commands::{InstallationContext, InteractionContext, SlashParameter};
    use std::sync::Arc;

    #[test]
    fn parity_fixture_slash_sync() {
        let input: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/parity/slash.input.json"))
                .unwrap();
        let text = |key: &str| input[key].as_str().unwrap();
        let leaf = SlashCommand::builder(
            text("leaf"),
            text("leaf_description"),
            Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .option(
            SlashParameter::new::<String>(text("parameter"), text("parameter_description"))
                .string_choice(text("choice_label"), text("choice_value")),
        )
        .build();
        let mut group = SlashCommandGroup::new(text("group"), text("group_description"));
        group.add_command(leaf).unwrap();
        let mut root = SlashCommandGroup::new(text("root"), text("root_description"))
            .contexts(vec![InteractionContext::Guild, InteractionContext::BotDm])
            .installation_types(vec![InstallationContext::Guild, InstallationContext::User]);
        root.add_group(group).unwrap();
        let mut tree = CommandTree::new();
        tree.add_group(root).unwrap();
        let plan = tree.sync_plan(None).unwrap();
        let actual = serde_json::to_value(&plan[&None][0]).unwrap();
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/parity/slash.expected.json"
        ))
        .unwrap();
        assert_eq!(actual, expected);
    }
}
