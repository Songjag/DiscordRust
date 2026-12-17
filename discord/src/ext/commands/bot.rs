//! High-level [`Bot`] — prefix commands, slash commands and cogs on top of
//! serenity's gateway client.
//!
//! Analogous to `discord.ext.commands.Bot` in discord.py.
//!
//! # Example
//!
//! ```rust
//! use discord::prelude::*;
//!
//! #[command]
//! async fn ping(ctx: Context) -> Result<()> { ctx.respond("Pong!").await }
//!
//! struct UtilityCog;
//! #[cog]
//! impl UtilityCog {
//!     #[command]
//!     async fn hello(&self, ctx: Context) -> Result<()> { ctx.respond("Hello!").await }
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<()> {
//!     let mut bot = Bot::new("!");
//!     bot.add_command(ping()).await?;
//!     bot.add_cog(UtilityCog).await?;
//!     assert!(bot.get_command("ping").await.is_some());
//!     // To connect in your application: bot.run(env("DISCORD_TOKEN")?).await?;
//!     Ok(())
//! }
//! ```

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use serenity::model::application::{CommandInteraction, Interaction};
use serenity::model::channel::{GuildChannel, Message, PartialGuildChannel};
use serenity::model::event::{
    GuildMemberUpdateEvent, InviteCreateEvent, InviteDeleteEvent, MessageUpdateEvent,
};
use serenity::model::gateway::Ready;
use serenity::model::guild::{Guild, Member, Role, UnavailableGuild};
use serenity::model::id::{ChannelId, GuildId, MessageId, RoleId};
use serenity::model::user::User;
use tokio::sync::{watch, OnceCell, RwLock};

use crate::ext::tasks::TaskLoop;

use crate::app_commands::{CommandTree, SlashCommand};
use crate::client::builder::BotBuilder;
use crate::client::BotState;
use crate::error::{ApiError, CheckError, ConversionError, Error, RegistrationError, Result};
use crate::ext::commands::checks::BoxedCheck;
use crate::ext::commands::cog::Cog;
use crate::ext::commands::command::{
    CogAfterInvoke, CogBeforeInvoke, Command, CommandErrorHandler,
};
use crate::ext::commands::context::Context;
use crate::ext::commands::group::CommandGroup;
use crate::ext::commands::messages::FrameworkMessages;
use crate::gateway::{EventHandler as GatewayEventHandler, Intents};
use crate::model::UserId;
use std::future::Future;

// ── Registry ──────────────────────────────────────────────────────────────────

/// The prefix command/cog registry, shared with the event dispatcher.
#[derive(Clone)]
struct Registry {
    /// Flat command map: primary names AND aliases → Command.
    commands: HashMap<String, Command>,
    /// Command groups, keyed by primary name and aliases.
    groups: HashMap<String, CommandGroup>,
    command_owners: HashMap<String, Arc<str>>,
    group_owners: HashMap<String, Arc<str>>,
}

impl Registry {
    fn new() -> Self {
        Self {
            commands: HashMap::new(),
            groups: HashMap::new(),
            command_owners: HashMap::new(),
            group_owners: HashMap::new(),
        }
    }

    fn add_command(&mut self, cmd: Command, case_insensitive: bool) -> Result<()> {
        let key = |n: &str| {
            if case_insensitive {
                n.to_lowercase()
            } else {
                n.to_owned()
            }
        };
        for name in cmd.all_names() {
            if self.commands.contains_key(&key(name)) || self.groups.contains_key(&key(name)) {
                return Err(Error::Registration(RegistrationError::DuplicateCommand {
                    name: name.to_owned(),
                }));
            }
        }
        let names: Vec<String> = cmd.all_names().map(key).collect();
        for name in names {
            self.commands.insert(name, cmd.clone());
        }
        Ok(())
    }

    fn add_group(&mut self, group: CommandGroup, case_insensitive: bool) -> Result<()> {
        let key = |n: &str| {
            if case_insensitive {
                n.to_lowercase()
            } else {
                n.to_owned()
            }
        };
        for name in group.all_names() {
            if self.groups.contains_key(&key(name)) || self.commands.contains_key(&key(name)) {
                return Err(Error::Registration(RegistrationError::DuplicateCommand {
                    name: name.to_owned(),
                }));
            }
        }
        let names: Vec<String> = group.all_names().map(key).collect();
        for name in names {
            self.groups.insert(name, group.clone());
        }
        Ok(())
    }
}

fn prefix_info(command: &Command, parent: Option<&str>) -> super::CommandInfo {
    let qualify =
        |name: &str| parent.map_or_else(|| name.to_owned(), |parent| format!("{parent} {name}"));
    super::CommandInfo {
        name: qualify(&command.name),
        kind: super::CommandKind::Prefix,
        description: command.description.clone(),
        aliases: command.aliases.iter().map(|alias| qualify(alias)).collect(),
        guild_id: None,
    }
}

fn prefix_group_info(group: &CommandGroup) -> super::CommandInfo {
    super::CommandInfo {
        name: group.name.clone(),
        kind: super::CommandKind::PrefixGroup,
        description: group.description.clone(),
        aliases: group.aliases.clone(),
        guild_id: None,
    }
}

// ── Bot ───────────────────────────────────────────────────────────────────────

type RegisteredListener = (Option<Arc<str>>, Arc<dyn GatewayEventHandler>);

/// Async prefix resolver used by [`Bot::dynamic_prefix`]: given a
/// message, return the candidate prefixes for it (for example a
/// per-guild prefix read from the closure's own storage). The longest
/// matching candidate wins, exactly like the static prefix list, and
/// the mention prefix still applies when enabled.
pub type PrefixResolver = Arc<
    dyn Fn(Message) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<String>> + Send>>
        + Send
        + Sync,
>;

/// High-level bot with prefix + slash command dispatch and cog support.
///
/// Analogous to `discord.ext.commands.Bot`.
///
/// ```no_run
/// use discord::prelude::*;
///
/// #[command]
/// async fn ping(ctx: Context) -> Result<()> {
///     ctx.send("Pong!").await?;
///     Ok(())
/// }
///
/// # async fn example() -> Result<()> {
/// let bot = Bot::new("!");
/// bot.add_command(ping()).await?;
/// bot.run(env("DISCORD_TOKEN")?).await
/// # }
/// ```
pub struct Bot {
    prefix: String,
    additional_prefixes: Vec<String>,
    dynamic_prefix: Option<PrefixResolver>,
    voice_manager: Option<Arc<crate::voice::VoiceManager>>,
    ui: crate::ui::runtime::UiRuntime,
    case_insensitive: bool,
    mention_prefix: bool,
    intents: Intents,
    shards: crate::client::sharding::ShardConfig,
    gateway: crate::client::telemetry::GatewayTelemetry,
    activity: Option<crate::model::Activity>,
    status: crate::model::Status,
    owner_ids: Vec<UserId>,
    guild_sync: Option<GuildId>,
    clear_commands_before_sync: bool,
    messages: FrameworkMessages,
    /// `None` installs the default, `Some(None)` disables help, and
    /// `Some(Some(command))` installs a custom help command at startup.
    help_command: Option<Option<Command>>,
    /// Token supplied via the builder (used by `start()`).
    token: Option<String>,
    registry: Arc<RwLock<Registry>>,
    tree: CommandTree,
    hybrid_cooldowns: super::cooldown::HybridCooldowns,
    hybrid_limiters: super::concurrency::HybridLimiters,
    cogs: HashMap<String, Arc<dyn Cog>>,
    registering_cog: Option<Arc<str>>,
    committed_registry: Option<Arc<RwLock<Registry>>>,
    listeners: Vec<RegisteredListener>,
    tasks: Vec<TaskLoop>,
    /// Global checks that run before every command (prefix and slash).
    global_checks: Vec<BoxedCheck>,
    /// Global before_invoke hook.
    before_invoke: Option<CogBeforeInvoke>,
    /// Global after_invoke hook.
    after_invoke: Option<CogAfterInvoke>,
    /// Global error handler (on_error).
    on_error: Option<CommandErrorHandler>,
    /// User-defined event handler (for on_ready, on_message, etc.)
    user_event_handler: Option<Arc<dyn GatewayEventHandler>>,
}

/// Intents used when none are configured: guilds, guild + DM messages and
/// message content (privileged — enable it in the Developer Portal).
fn default_intents() -> Intents {
    Intents::GUILDS
        | Intents::GUILD_MESSAGES
        | Intents::DIRECT_MESSAGES
        | Intents::GUILD_MESSAGE_REACTIONS
        | Intents::MESSAGE_CONTENT
}

// Stage registration resources while calling an arbitrary async Cog::register.
// Dropping the future restores them synchronously, including on cancellation.
struct CogRegistration<'a> {
    bot: &'a mut Bot,
    original_registry: Arc<RwLock<Registry>>,
    rollback: Option<(CommandTree, usize)>,
}

impl Drop for CogRegistration<'_> {
    fn drop(&mut self) {
        self.bot.registry = self.original_registry.clone();
        self.bot.registering_cog = None;
        self.bot.committed_registry = None;
        self.bot.tree.registration_owner = None;
        if let Some((tree, listener_count)) = self.rollback.take() {
            self.bot.tree = tree;
            self.bot.listeners.truncate(listener_count);
        }
    }
}

impl Bot {
    /// Return a [`BotBuilder`] to configure and construct a bot.
    pub fn builder() -> BotBuilder {
        BotBuilder::new()
    }

    /// Create a bot with a prefix, per DESIGN.md: `Bot::new("!")`.
    ///
    /// The token is passed to `run()` later.
    pub fn new(prefix: &str) -> Self {
        Self {
            prefix: prefix.to_string(),
            additional_prefixes: Vec::new(),
            dynamic_prefix: None,
            voice_manager: None,
            ui: crate::ui::runtime::UiRuntime::default(),
            case_insensitive: true,
            mention_prefix: true,
            intents: default_intents(),
            shards: crate::client::sharding::ShardConfig::default(),
            gateway: crate::client::telemetry::GatewayTelemetry::default(),
            activity: None,
            status: crate::model::Status::Online,
            owner_ids: Vec::new(),
            guild_sync: None,
            clear_commands_before_sync: false,
            messages: FrameworkMessages::default(),
            help_command: None,
            token: None,
            registry: Arc::new(RwLock::new(Registry::new())),
            tree: CommandTree::new(),
            hybrid_cooldowns: super::cooldown::HybridCooldowns::default(),
            hybrid_limiters: super::concurrency::HybridLimiters::default(),
            cogs: HashMap::new(),
            registering_cog: None,
            committed_registry: None,
            listeners: Vec::new(),
            tasks: Vec::new(),
            global_checks: Vec::new(),
            before_invoke: None,
            after_invoke: None,
            on_error: None,
            user_event_handler: None,
        }
    }

    /// Construct a bot from a [`BotBuilder`].
    pub async fn from_builder(builder: BotBuilder) -> Result<Self> {
        let mut bot = Bot::new(builder.prefix.as_deref().unwrap_or("!"));
        bot.case_insensitive = builder.case_insensitive;
        builder.client.shards.validate()?;
        bot.shards = builder.client.shards;
        bot.intents = builder.client.intents;
        bot.owner_ids = builder.client.owner_ids;
        bot.token = builder.client.token;
        Ok(bot)
    }

    // ── Configuration (chainable) ─────────────────────────────────────────────

    /// Use Discord's recommended shard count. Incompatible with explicit count/ID.
    pub fn sharding(mut self, enabled: bool) -> Self {
        self.shards.auto = enabled;
        self
    }

    /// Set the total bot-wide shard count; this process runs all unless an ID is set.
    pub fn shard_count(mut self, count: u32) -> Self {
        self.shards.count = Some(count);
        self
    }

    /// Run only this shard in this process; requires an explicit total.
    pub fn shard_id(mut self, id: u32) -> Self {
        self.shards.id = Some(id);
        self
    }

    /// Read-only snapshot of runners in this process, empty before startup.
    /// This does not imply that every runner is ready or connected.
    pub async fn shard_info(&self) -> crate::client::ShardInfo {
        let manager = self.gateway.manager().await;
        match manager {
            Some(manager) => crate::client::sharding::inspect(&manager).await,
            None => crate::client::ShardInfo::default(),
        }
    }

    /// Latest per-shard heartbeat samples in this process, sorted by shard ID.
    /// `None` on a runner means no measured acknowledgement; before startup the
    /// list is empty. Other cluster processes and HTTP response times are excluded.
    ///
    /// ```no_run
    /// use discord::prelude::*;
    /// async fn inspect(bot: &Bot) {
    ///     for shard in bot.latencies().await { println!("{shard}"); }
    ///     let average: Option<Duration> = bot.latency().await;
    ///     let shard_zero: Option<Duration> = bot.shard_latency(0).await;
    ///     let limits: Option<SessionStartLimit> = bot.session_start_limit().await;
    /// }
    /// ```
    pub async fn latencies(&self) -> Vec<crate::client::ShardLatency> {
        self.gateway.latencies().await
    }

    /// Average of measured local shard latencies, or `None` without heartbeat data.
    /// Missing samples are excluded. Fractional nanoseconds are truncated.
    pub async fn latency(&self) -> Option<std::time::Duration> {
        self.gateway.latency().await
    }

    /// Latest heartbeat latency for one local shard. Returns `None` before startup,
    /// after shutdown, when the shard is absent from this process (for example,
    /// in another cluster process), or before its first heartbeat acknowledgement.
    /// A missing sample is never replaced by zero.
    pub async fn shard_latency(&self, shard_id: u32) -> Option<std::time::Duration> {
        self.gateway.shard_latency(shard_id).await
    }

    /// Last startup session-limit snapshot, without locally estimated decrements.
    /// `None` before the request succeeds; retained after shutdown and replaced
    /// on a new run. A failed fetch leaves limits unknown in fixed-shard modes;
    /// auto sharding requires a successful gateway response to choose its count.
    pub async fn session_start_limit(&self) -> Option<crate::client::SessionStartLimit> {
        self.gateway.session_start_limit().await
    }

    /// Register a task which starts automatically after the first Ready event.
    pub fn add_task(&mut self, task: TaskLoop) -> Result<()> {
        if self
            .tasks
            .iter()
            .any(|existing| existing.name() == task.name())
        {
            return Err(RegistrationError::DuplicateCommand {
                name: task.name().to_owned(),
            }
            .into());
        }
        self.tasks.push(task);
        Ok(())
    }

    /// Set the activity sent when the bot connects.
    pub fn activity(mut self, activity: crate::model::Activity) -> Self {
        self.activity = Some(activity);
        self
    }

    /// Set the online status sent when the bot connects.
    pub fn status(mut self, status: crate::model::Status) -> Self {
        self.status = status;
        self
    }

    /// Set the framework-owned user-facing strings (default help, default
    /// error replies, unknown-command suggestions). Defaults are English;
    /// see [`FrameworkMessages::vietnamese`] for the legacy wording.
    pub fn messages(mut self, messages: FrameworkMessages) -> Self {
        self.messages = messages;
        self
    }

    /// The framework-owned strings currently configured.
    pub fn framework_messages(&self) -> &FrameworkMessages {
        &self.messages
    }

    /// Set gateway intents; the defaults include guilds, messages, DMs, reactions, and message content.
    pub fn intents(mut self, intents: Intents) -> Self {
        self.intents = intents;
        self
    }

    /// Enable Songbird voice support (off by default).
    /// Voice intents are added at startup, independently of `.intents()` order.
    pub fn voice(mut self, enabled: bool) -> Self {
        self.voice_manager = enabled.then(crate::voice::VoiceManager::new);
        self
    }

    fn effective_intents(&self) -> Intents {
        if self.voice_manager.is_some() {
            self.intents | Intents::GUILD_VOICE_STATES
        } else {
            self.intents
        }
    }

    /// Join a voice channel after the gateway is ready; requires `.voice(true)`.
    pub async fn join_voice(
        &self,
        guild_id: GuildId,
        channel_id: ChannelId,
    ) -> Result<crate::voice::VoiceCall> {
        let manager = self
            .voice_manager
            .clone()
            .ok_or_else(|| Error::other("voice is disabled; enable Bot::voice(true)"))?;
        manager
            .join(guild_id, channel_id)
            .await
            .map_err(|e| Error::other(format!("could not join voice: {e}")))?;
        Ok(crate::voice::VoiceCall::new(guild_id, manager))
    }

    /// Disconnect from voice and remove this guild's call.
    pub async fn leave_voice(&self, guild_id: GuildId) -> Result<()> {
        let manager = self
            .voice_manager
            .as_ref()
            .ok_or_else(|| Error::other("voice is disabled; enable Bot::voice(true)"))?;
        crate::voice::VoiceCall::new(guild_id, manager.clone())
            .leave()
            .await
    }

    /// Replace the textual prefixes (first nonempty value becomes primary).
    pub fn prefixes<I, S>(mut self, prefixes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut prefixes = prefixes
            .into_iter()
            .map(Into::into)
            .filter(|p: &String| !p.is_empty());
        if let Some(primary) = prefixes.next() {
            self.prefix = primary;
            self.additional_prefixes = prefixes.collect();
        }
        self
    }

    /// Register a stateless persistent view factory before connecting.
    pub async fn add_persistent_view<V: crate::ui::runtime::InteractiveView + Default>(&self) {
        self.ui.add_persistent_view::<V>().await;
    }

    /// Register a dynamic custom-ID handler. Existing views take priority;
    /// overlapping dynamic patterns use registration order (first match wins).
    pub async fn add_dynamic_item(&self, item: crate::ui::DynamicItem) {
        self.ui.add_dynamic_item(item).await;
    }

    /// Who counts as owner for `owner_only`. Default: fetched from Discord.
    pub fn owner_id(mut self, id: UserId) -> Self {
        self.owner_ids.push(id);
        self
    }

    /// During development: sync every slash command into one guild
    /// (instant) instead of globally (can take up to an hour).
    pub fn guild_sync(mut self, guild_id: GuildId) -> Self {
        self.guild_sync = Some(guild_id);
        self
    }

    /// Clear existing global and development-guild commands before each initial
    /// command-tree synchronization. Default: `false`.
    ///
    /// The cleared scopes are exactly those returned by
    /// [`CommandTree::clear_all`]; unrelated guilds are not touched. If clearing
    /// or syncing fails, the next `Ready` event retries the complete operation.
    pub fn clear_commands_before_sync(mut self, yes: bool) -> Self {
        self.clear_commands_before_sync = yes;
        self
    }

    /// Choose the help command installed when the bot starts.
    ///
    /// The builder distinguishes three states: not calling this method installs
    /// the standard help command, `help_command(None)` disables automatic help,
    /// and `help_command(Some(command))` registers that command as `help`.
    /// Existing registrations named `help` are never replaced.
    pub fn help_command(mut self, command: Option<Command>) -> Self {
        self.help_command = Some(command);
        self
    }

    /// `!PING` and `!ping` behave the same. Default: `true`.
    pub fn case_insensitive(mut self, yes: bool) -> Self {
        self.case_insensitive = yes;
        self
    }

    /// `@Bot ping` also runs commands. Default: `true`.
    /// Resolve prefixes dynamically per message, replacing the static
    /// prefix list (the mention prefix still applies when enabled).
    ///
    /// The closure may capture its own state — for example an
    /// `Arc<RwLock<HashMap<GuildId, String>>>` of per-guild prefixes.
    /// Returning an empty list means "no prefix for this message".
    pub fn dynamic_prefix<F, Fut>(mut self, resolver: F) -> Self
    where
        F: Fn(Message) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Vec<String>> + Send + 'static,
    {
        self.dynamic_prefix = Some(Arc::new(move |message| Box::pin(resolver(message))));
        self
    }

    /// Choose whether mentioning the bot can invoke prefix commands.
    pub fn mention_prefix(mut self, yes: bool) -> Self {
        self.mention_prefix = yes;
        self
    }

    /// Add a global check that runs before every command (prefix and slash).
    ///
    /// Analogous to `discord.py`'s `Bot.add_check()` or `bot.check()`.
    pub fn add_check(mut self, check: BoxedCheck) -> Self {
        self.global_checks.push(check);
        self
    }

    /// Register an async global check for prefix, slash, and hybrid commands.
    pub fn bot_check<F, Fut>(mut self, check: F) -> Self
    where
        F: Fn(Context) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.global_checks
            .push(Arc::new(crate::ext::commands::checks::FunctionCheck(check)));
        self
    }

    /// Set a global `before_invoke` hook that runs before every command.
    pub fn before_invoke<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(Context) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.before_invoke = Some(Arc::new(move |ctx| Box::pin(f(ctx))));
        self
    }

    /// Set a global `after_invoke` hook that runs after every command.
    pub fn after_invoke<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(Context, Result<()>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.after_invoke = Some(Arc::new(move |ctx, result| Box::pin(f(ctx, result))));
        self
    }

    /// Set a global error handler (`on_error`).
    ///
    /// This is the final fallback for unhandled command errors.
    pub fn on_error<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(Context, Error) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.on_error = Some(Arc::new(move |ctx, err| Box::pin(f(ctx, err))));
        self
    }

    /// Set a global event handler for gateway events (on_ready, on_message, etc.).
    ///
    /// This allows handling events like `on_member_join`, `on_message_edit`, etc.
    /// The handler receives the Serenity context and the event data.
    pub fn event_handler<H: GatewayEventHandler>(mut self, handler: H) -> Self {
        self.user_event_handler = Some(Arc::new(handler));
        self
    }

    /// Add an event constructor or cog listener without replacing other listeners.
    pub fn add_listener<H: GatewayEventHandler>(&mut self, handler: H) {
        self.listeners
            .push((self.registering_cog.clone(), Arc::new(handler)));
    }

    // ── Command registration ──────────────────────────────────────────────────

    /// Register a prefix command.
    ///
    /// Returns an error if a command with the same name (or alias) is already
    /// registered.
    pub async fn add_command(&self, mut cmd: Command) -> Result<()> {
        self.hybrid_cooldowns.share(&mut cmd.cooldown);
        self.hybrid_limiters
            .share(&cmd.max_concurrency, &mut cmd.concurrency_limiter);
        let mut registry = self.registry.write().await;
        if let Some(owner) = &self.registering_cog {
            let keys: Vec<_> = cmd
                .all_names()
                .map(|name| {
                    if self.case_insensitive {
                        name.to_lowercase()
                    } else {
                        name.to_owned()
                    }
                })
                .collect();
            registry.add_command(cmd, self.case_insensitive)?;
            registry
                .command_owners
                .extend(keys.into_iter().map(|key| (key, owner.clone())));
            Ok(())
        } else {
            registry.add_command(cmd, self.case_insensitive)
        }
    }

    /// Install the default help command unless a custom `help` already exists.
    pub async fn add_default_help(&self) -> Result<()> {
        let registry = Arc::downgrade(self.committed_registry.as_ref().unwrap_or(&self.registry));
        let prefix = self.prefix.clone();
        let help_title = self.messages.help_title.clone();
        let help_footer = self.messages.help_footer.clone();
        let help_description = self.messages.help_description.clone();
        let command = Command::builder(
            "help",
            Arc::new(move |ctx| {
                let registry = registry.clone();
                let prefix = prefix.clone();
                let help_title = help_title.clone();
                let help_footer = help_footer.clone();
                Box::pin(async move {
                    let registry = registry
                        .upgrade()
                        .ok_or_else(|| Error::other("bot has shut down"))?;
                    let registry = registry.read().await;
                    let mut lines: Vec<String> = registry
                        .commands
                        .values()
                        .filter(|cmd| !cmd.hidden && cmd.enabled)
                        .map(|cmd| {
                            format!(
                                "`{prefix}{}` — {}",
                                cmd.name,
                                cmd.description.as_deref().unwrap_or("")
                            )
                        })
                        .collect();
                    for group in registry.groups.values() {
                        lines.extend(
                            group
                                .commands()
                                .filter(|cmd| !cmd.hidden && cmd.enabled)
                                .map(|cmd| {
                                    format!(
                                        "`{prefix}{} {}` — {}",
                                        group.name,
                                        cmd.name,
                                        cmd.description.as_deref().unwrap_or("")
                                    )
                                }),
                        );
                    }
                    lines.sort();
                    lines.dedup();
                    drop(registry);
                    let mut content = format!("{help_title}\n");
                    for line in lines {
                        content.extend(line.chars().take(1800));
                        content.push('\n');
                    }
                    if !help_footer.is_empty() {
                        content.push_str(&help_footer);
                        content.push('\n');
                    }
                    let pages = crate::ui::Paginator::from_lines([content], 1900)?
                        .for_user(ctx.author_id());
                    ctx.send_paginator(pages).await?;
                    Ok(())
                })
            }),
        )
        .description(help_description)
        .build();
        let mut registry = self.registry.write().await;
        if !registry.commands.contains_key("help") && !registry.groups.contains_key("help") {
            registry.add_command(command, self.case_insensitive)?;
            if let Some(owner) = &self.registering_cog {
                registry.command_owners.insert("help".into(), owner.clone());
            }
        }
        Ok(())
    }

    async fn install_help_command(&self) -> Result<()> {
        match &self.help_command {
            None => self.add_default_help().await,
            Some(None) => Ok(()),
            Some(Some(command)) => {
                if self.get_command("help").await.is_some()
                    || self.get_group("help").await.is_some()
                {
                    return Ok(());
                }
                let mut command = command.clone();
                command.name = "help".to_owned();
                self.add_command(command).await
            }
        }
    }

    /// Register a prefix command group.
    pub async fn add_group(&self, mut group: CommandGroup) -> Result<()> {
        group.share_hybrid_cooldowns(&self.hybrid_cooldowns);
        group.share_hybrid_limiters(&self.hybrid_limiters);
        let mut registry = self.registry.write().await;
        if let Some(owner) = &self.registering_cog {
            let keys: Vec<_> = group
                .all_names()
                .map(|name| {
                    if self.case_insensitive {
                        name.to_lowercase()
                    } else {
                        name.to_owned()
                    }
                })
                .collect();
            registry.add_group(group, self.case_insensitive)?;
            registry
                .group_owners
                .extend(keys.into_iter().map(|key| (key, owner.clone())));
            Ok(())
        } else {
            registry.add_group(group, self.case_insensitive)
        }
    }

    /// Register a slash command. Synced to Discord when the bot connects.
    pub fn add_slash(&mut self, mut cmd: SlashCommand) -> Result<()> {
        self.hybrid_cooldowns.share(&mut cmd.cooldown);
        self.hybrid_limiters
            .share(&cmd.max_concurrency, &mut cmd.concurrency_limiter);
        self.tree.add_command(cmd)
    }

    /// Register a slash group with one or more child commands.
    pub fn add_slash_group(
        &mut self,
        mut group: crate::app_commands::SlashCommandGroup,
    ) -> Result<()> {
        group.share_hybrid_cooldowns(&self.hybrid_cooldowns);
        group.share_hybrid_limiters(&self.hybrid_limiters);
        self.tree.add_group(group)
    }

    /// Register a user or message context menu.
    pub fn add_context_menu(
        &mut self,
        menu: crate::app_commands::ContextMenuCommand,
    ) -> Result<()> {
        self.tree.add_context_menu(menu)
    }

    /// Set dynamic command/option/choice translations used at synchronization.
    /// Static declarations retain priority for each locale.
    pub fn set_translator(&mut self, translator: crate::app_commands::Translator) {
        self.tree.set_translator(translator);
    }

    /// Direct access to the slash command tree.
    pub fn app_commands_mut(&mut self) -> &mut CommandTree {
        &mut self.tree
    }

    // ── Cog management ────────────────────────────────────────────────────────

    /// Load a cog into the bot: registers all of its commands.
    pub async fn add_cog(&mut self, cog: impl Cog) -> Result<()> {
        if self.registering_cog.is_some() {
            return Err(Error::other("nested cog registration is not supported"));
        }
        let name = cog.name().to_owned();
        if self.cogs.contains_key(&name) {
            return Err(RegistrationError::DuplicateCog { name }.into());
        }
        let cog = Arc::new(cog);
        let registry = self.registry.read().await.clone();
        let original_registry =
            std::mem::replace(&mut self.registry, Arc::new(RwLock::new(registry)));
        let rollback = Some((self.tree.clone(), self.listeners.len()));
        self.committed_registry = Some(original_registry.clone());
        self.registering_cog = Some(Arc::from(name.as_str()));
        self.tree.registration_owner = self.registering_cog.clone();
        let mut registration = CogRegistration {
            bot: self,
            original_registry,
            rollback,
        };
        cog.clone().register(registration.bot).await?;
        let staged = registration.bot.registry.read().await.clone();
        *registration.original_registry.write().await = staged;
        registration.rollback = None;
        registration.bot.cogs.insert(name, cog);
        Ok(())
    }

    /// Run unload before detaching registrations. If unload fails, keep the cog.
    /// The next application-command sync excludes all removed registrations.
    pub async fn remove_cog(&mut self, name: &str) -> Result<()> {
        if self.registering_cog.is_some() {
            return Err(Error::other("cannot unload a cog during registration"));
        }
        let cog = self
            .cogs
            .get(name)
            .ok_or_else(|| RegistrationError::CogNotFound { name: name.into() })?;
        cog.on_unload().await?;
        self.remove_cog_entries(name).await;
        self.cogs.remove(name);
        Ok(())
    }

    async fn remove_cog_entries(&mut self, name: &str) {
        let mut registry = self.registry.write().await;
        let Registry {
            commands,
            groups,
            command_owners,
            group_owners,
        } = &mut *registry;
        commands.retain(|key, _| command_owners.get(key).map(AsRef::as_ref) != Some(name));
        groups.retain(|key, _| group_owners.get(key).map(AsRef::as_ref) != Some(name));
        command_owners.retain(|_, owner| owner.as_ref() != name);
        group_owners.retain(|_, owner| owner.as_ref() != name);
        self.listeners
            .retain(|(owner, _)| owner.as_deref() != Some(name));
        self.tree.remove_cog_entries(name);
    }

    // ── Queries ───────────────────────────────────────────────────────────────

    /// Look up a registered command by name or alias.
    pub async fn get_command(&self, name: &str) -> Option<Command> {
        let registry = self.registry.read().await;
        if let Some(command) = registry.commands.get(name) {
            return Some(command.clone());
        }
        // Grouped children resolve through "group child" (Part 16 parity).
        let (parent, child) = name.split_once(' ')?;
        let found = registry
            .groups
            .get(parent)?
            .commands()
            .find(|command| command.all_names().any(|alias| alias == child))
            .cloned();
        found
    }

    /// Look up a command group by name.
    pub async fn get_group(&self, name: &str) -> Option<CommandGroup> {
        self.registry.read().await.groups.get(name).cloned()
    }

    /// Inspect a prefix command or group by name/alias, including `group child`.
    /// The detached metadata cannot mutate the registry or cooldown state.
    pub async fn get_prefix_command(&self, name: &str) -> Option<super::CommandInfo> {
        let key = if self.case_insensitive {
            name.to_lowercase()
        } else {
            name.to_owned()
        };
        let registry = self.registry.read().await;
        if let Some(command) = registry.commands.get(&key) {
            return Some(prefix_info(command, None));
        }
        if let Some(group) = registry.groups.get(&key) {
            return Some(prefix_group_info(group));
        }
        let (parent, child) = key.split_once(' ')?;
        let group = registry.groups.get(parent)?;
        let command = group.commands().find(|command| {
            command.all_names().any(|name| {
                if self.case_insensitive {
                    name.to_lowercase() == child
                } else {
                    name == child
                }
            })
        })?;
        Some(prefix_info(command, Some(&group.name)))
    }

    /// Inspect a global slash command/group, including `group child`.
    /// Use `get_guild_slash_command` for a guild override (global fallback).
    pub fn get_slash_command(&self, name: &str) -> Option<super::CommandInfo> {
        self.tree.command_infos().into_iter().find(|info| {
            info.guild_id.is_none()
                && matches!(
                    info.kind,
                    super::CommandKind::Slash | super::CommandKind::SlashGroup
                )
                && info.name == name
        })
    }

    /// Inspect a guild slash command/group, falling back to global scope.
    pub fn get_guild_slash_command(
        &self,
        guild: GuildId,
        name: &str,
    ) -> Option<super::CommandInfo> {
        // A guild top-level registration shadows the entire global command/group.
        let root = name.split(' ').next()?;
        let scope = if self.tree.get_guild_command(guild, root).is_some()
            || self.tree.get_guild_group(guild, root).is_some()
        {
            Some(guild)
        } else {
            None
        };
        self.tree.command_infos().into_iter().find(|info| {
            info.guild_id == scope
                && matches!(
                    info.kind,
                    super::CommandKind::Slash | super::CommandKind::SlashGroup
                )
                && info.name == name
        })
    }

    /// Snapshot every registration, deduplicating aliases; children are qualified.
    pub async fn commands(&self) -> Vec<super::CommandInfo> {
        let registry = self.registry.read().await;
        let mut infos = std::collections::BTreeMap::new();
        for command in registry.commands.values() {
            let info = prefix_info(command, None);
            infos.insert((info.name.clone(), info.kind), info);
        }
        for group in registry.groups.values() {
            let info = prefix_group_info(group);
            infos.insert((info.name.clone(), info.kind), info);
            for command in group.commands() {
                let info = prefix_info(command, Some(&group.name));
                infos.insert((info.name.clone(), info.kind), info);
            }
        }
        drop(registry);
        let mut infos: Vec<_> = infos
            .into_values()
            .chain(self.tree.command_infos())
            .collect();
        super::inspection::sort_commands(&mut infos);
        infos
    }

    /// Inspect a cog without exposing callable hooks or a registry handle.
    pub fn get_cog(&self, name: &str) -> Option<super::CogInfo> {
        self.cogs.contains_key(name).then(|| super::CogInfo {
            name: name.to_owned(),
        })
    }

    /// Snapshot cog names in deterministic order.
    pub fn cogs(&self) -> Vec<super::CogInfo> {
        let mut cogs: Vec<_> = self
            .cogs
            .keys()
            .map(|name| super::CogInfo { name: name.clone() })
            .collect();
        cogs.sort_by(|a, b| a.name.cmp(&b.name));
        cogs
    }

    /// The configured command prefix.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    // ── Lifecycle ─────────────────────────────────────────────────────────────

    /// Connect using the token given to the builder.
    pub async fn start(self) -> Result<()> {
        let token = self
            .token
            .clone()
            .ok_or_else(|| Error::other("Discord token not set"))?;
        self.run(token).await
    }

    /// Connect to Discord and process events until shutdown.
    ///
    /// Per DESIGN.md: `Bot::new("!").run(env("DISCORD_TOKEN")?).await`
    ///
    /// Graceful shutdown: Ctrl-C (and SIGTERM on Unix) stops new command
    /// invocations, signals background tasks, closes shard connections and
    /// waiters, detaches tasks, then runs every cog's `on_unload` hook
    /// before returning `Ok(())`. A second signal during shutdown forces
    /// immediate process exit (code 130).
    pub async fn run(&self, token: impl AsRef<str>) -> Result<()> {
        use songbird::SerenityInit;
        let shard_start = self.shards.validate()?;
        self.install_help_command().await?;
        let intents = self.effective_intents();
        let (task_shutdown, task_signal) = watch::channel(false);
        let shutting_down = Arc::new(AtomicBool::new(false));
        let tasks = self.tasks.clone();
        let task_cleanup = tasks.clone();
        let voice_manager = self.voice_manager.clone();
        let dispatcher = Dispatcher {
            registry: self.registry.clone(),
            tree: Arc::new(self.tree.clone()),
            prefix: self.prefix.clone(),
            additional_prefixes: self.additional_prefixes.clone(),
            dynamic_prefix: self.dynamic_prefix.clone(),
            voice_manager: self.voice_manager.clone(),
            ui: self.ui.clone(),
            gateway: self.gateway.clone(),
            case_insensitive: self.case_insensitive,
            mention_prefix: self.mention_prefix,
            owner_ids: self.owner_ids.clone(),
            guild_sync: self.guild_sync,
            clear_commands_before_sync: self.clear_commands_before_sync,
            messages: self.messages.clone(),
            shutting_down: shutting_down.clone(),
            state: Arc::new(OnceCell::new()),
            synced: AtomicBool::new(false),
            global_checks: self.global_checks.clone(),
            before_invoke: self.before_invoke.clone(),
            after_invoke: self.after_invoke.clone(),
            on_error: self.on_error.clone(),
            user_event_handler: {
                let handlers: Vec<_> = self
                    .user_event_handler
                    .iter()
                    .cloned()
                    .chain(self.listeners.iter().map(|(_, handler)| handler.clone()))
                    .collect();
                (!handlers.is_empty()).then(|| {
                    Arc::new(crate::gateway::EventHandlers(handlers))
                        as Arc<dyn GatewayEventHandler>
                })
            },
            tasks,
            task_signal: task_signal.clone(),
        };

        let event_state = dispatcher.state.clone();
        let raw_forwarder = RawEventForwarder {
            user_event_handler: dispatcher.user_event_handler.clone(),
            state: event_state.clone(),
        };
        let mut builder = serenity::Client::builder(token.as_ref().trim(), intents)
            .event_handler(dispatcher)
            .raw_event_handler(raw_forwarder)
            .status(self.status.into_gateway());
        if let Some(activity) = self.activity.clone() {
            builder = builder.activity(activity.into_gateway());
        }
        let builder = if let Some(manager) = voice_manager {
            builder
                .register_songbird_with(manager.songbird.clone())
                .type_map_insert::<crate::voice::VoiceManagerKey>(manager)
        } else {
            builder
        };
        let mut client = builder.await.map_err(ApiError)?;
        self.gateway.begin(&client.shard_manager).await;

        // Keep the signal waiter scoped to this run. In particular, a Ctrl-C
        // while auto-sharding fetches /gateway/bot must not be silently lost:
        // Serenity's shutdown_all is a no-op until a runner exists.
        let shards = client.shard_manager.clone();
        let shutdown_shards = shards.clone();
        let shutdown_flag = shutting_down.clone();
        let task_shutdown_signal = task_shutdown.clone();
        let shutdown = async move {
            wait_for_shutdown_signal().await?;
            eprintln!("⏹  Shutting down...");
            shutdown_flag.store(true, Ordering::SeqCst);
            // A second signal forces immediate exit instead of hanging on
            // a stuck unload hook or shard close.
            tokio::spawn(async {
                let _ = wait_for_shutdown_signal().await;
                eprintln!("⏹  Second signal received; exiting immediately.");
                std::process::exit(130);
            });
            let _ = task_shutdown_signal.send(true);
            let mut poll = tokio::time::interval(std::time::Duration::from_millis(50));
            while shutdown_shards.shards_instantiated().await.is_empty() {
                poll.tick().await;
            }
            shutdown_shards.shutdown_all().await;
            std::io::Result::Ok(())
        };
        let result = tokio::select! {
            result = shard_start.run(&mut client, &self.gateway) => result,
            stopped = shutdown => stopped.map_err(Into::into),
        };
        // A terminal error from one shard must also close its siblings.
        shards.shutdown_all().await;
        self.gateway.finish().await;
        if let Some(state) = event_state.get() {
            state.close_waiters();
        }
        let _ = task_shutdown.send(true);
        for task in &task_cleanup {
            task.detach(&task_signal).await;
        }
        // Cog unload hooks run last, after shards/tasks/waiters are closed.
        // A failing hook is logged, never masks the run result.
        let mut cog_names: Vec<&String> = self.cogs.keys().collect();
        cog_names.sort();
        for name in cog_names {
            if let Err(error) = self.cogs[name].on_unload().await {
                eprintln!("⚠️  Cog `{name}` on_unload failed: {error}");
            }
        }
        result
    }
}

// ── Default error replies (DESIGN.md §9) ──────────────────────────────────────

/// Text the framework replies with when a command fails and no handler exists.
/// `None` = stay silent.
fn default_error_reply(messages: &FrameworkMessages, err: &Error, command: &str) -> Option<String> {
    let render = FrameworkMessages::render;
    Some(match err {
        Error::Check(CheckError::BotMissingPermission { permission }) => render(
            &messages.bot_missing_permission,
            &[("permission", permission)],
        ),
        Error::Check(_) => messages.check_failed.clone(),
        Error::Cooldown(cd) => render(
            &messages.cooldown,
            &[("seconds", &format!("{:.1}", cd.retry_after.as_secs_f64()))],
        ),
        Error::Conversion(ConversionError::ParseFailed {
            input,
            target_type,
            reason,
        }) => render(
            &messages.invalid_argument,
            &[
                ("input", input),
                ("target_type", target_type),
                ("reason", reason),
            ],
        ),
        Error::Conversion(ConversionError::MissingArgument { target_type }) => render(
            &messages.missing_argument,
            &[("target_type", target_type), ("command", command)],
        ),
        Error::Conversion(ConversionError::EntityNotFound { entity_type, input }) => render(
            &messages.entity_not_found,
            &[("entity_type", entity_type), ("input", input)],
        ),
        other => {
            eprintln!("💥 Error in command `{command}`: {other}");
            messages.generic_error.clone()
        }
    })
}

// ── Event dispatcher ──────────────────────────────────────────────────────────

/// Internal event handler that routes gateway events to commands.
/// Forwards raw gateway events to the user's event handler. Serenity
/// exposes raw events through a separate trait (`RawEventHandler`), so
/// they cannot ride on the Dispatcher's `EventHandler` impl.
struct RawEventForwarder {
    user_event_handler: Option<Arc<dyn GatewayEventHandler>>,
    state: Arc<OnceCell<Arc<BotState>>>,
}

#[async_trait]
impl serenity::client::RawEventHandler for RawEventForwarder {
    async fn raw_event(&self, ctx: serenity::client::Context, event: crate::model::GatewayEvent) {
        if let Some(state) = self.state.get() {
            state.events.dispatch(&event);
        }
        if let Some(handler) = &self.user_event_handler {
            handler.raw_event(ctx, event).await;
        }
    }
}

fn group_command_listing(
    messages: &FrameworkMessages,
    prefix: &str,
    group: &CommandGroup,
) -> String {
    let mut commands: Vec<_> = group.commands().collect();
    commands.sort_unstable_by(|left, right| left.name.cmp(&right.name));
    let mut text = format!(
        "{}\n",
        FrameworkMessages::render(
            &messages.group_subcommands,
            &[("prefix", prefix), ("group", &group.name)]
        )
    );
    for command in commands {
        text.push_str(&format!(
            "`{prefix}{} {}` — {}\n",
            group.name,
            command.name,
            command.description.as_deref().unwrap_or("")
        ));
    }
    text
}

/// Levenshtein edit distance over Unicode scalar values.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(ca != cb);
            current[j + 1] = substitution.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

/// Closest registered name within a small edit distance, or `None` when
/// nothing is close enough to suggest. Ties break alphabetically because
/// callers pass a sorted name list and only strictly smaller distances win.
fn closest_command_name<'a>(
    attempted: &str,
    names: &[&'a str],
    case_insensitive: bool,
) -> Option<&'a str> {
    let attempted_key = if case_insensitive {
        attempted.to_lowercase()
    } else {
        attempted.to_owned()
    };
    let mut best: Option<(&str, usize)> = None;
    for name in names {
        let key = if case_insensitive {
            name.to_lowercase()
        } else {
            (*name).to_owned()
        };
        let distance = edit_distance(&attempted_key, &key);
        if distance == 0 || distance > 2 {
            continue;
        }
        if best.is_none_or(|(_, best_distance)| distance < best_distance) {
            best = Some((name, distance));
        }
    }
    best.map(|(name, _)| name)
}

async fn clear_then_sync<C, S, CFut, SFut, Cleared, Synced>(
    enabled: bool,
    clear: C,
    sync: S,
) -> Result<(Option<Cleared>, Synced)>
where
    C: FnOnce() -> CFut,
    CFut: Future<Output = Result<Cleared>>,
    S: FnOnce() -> SFut,
    SFut: Future<Output = Result<Synced>>,
{
    let cleared = if enabled { Some(clear().await?) } else { None };
    let synced = sync().await?;
    Ok((cleared, synced))
}

/// Wait for Ctrl-C, plus SIGTERM on Unix.
async fn wait_for_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}

struct Dispatcher {
    registry: Arc<RwLock<Registry>>,
    tree: Arc<CommandTree>,
    prefix: String,
    additional_prefixes: Vec<String>,
    dynamic_prefix: Option<PrefixResolver>,
    voice_manager: Option<Arc<crate::voice::VoiceManager>>,
    ui: crate::ui::runtime::UiRuntime,
    gateway: crate::client::telemetry::GatewayTelemetry,
    case_insensitive: bool,
    mention_prefix: bool,
    owner_ids: Vec<UserId>,
    guild_sync: Option<GuildId>,
    clear_commands_before_sync: bool,
    messages: FrameworkMessages,
    /// Set on shutdown signal; new command invocations are refused.
    shutting_down: Arc<AtomicBool>,
    /// Built lazily from the first event's serenity context.
    state: Arc<OnceCell<Arc<BotState>>>,
    /// Slash commands are synced once, not on every reconnect.
    synced: AtomicBool,
    /// Global checks
    global_checks: Vec<BoxedCheck>,
    /// Global before_invoke hook
    before_invoke: Option<CogBeforeInvoke>,
    /// Global after_invoke hook
    after_invoke: Option<CogAfterInvoke>,
    /// Global error handler
    on_error: Option<CommandErrorHandler>,
    /// User-defined event handler (for on_ready, on_message, etc.)
    user_event_handler: Option<Arc<dyn GatewayEventHandler>>,
    tasks: Vec<TaskLoop>,
    task_signal: watch::Receiver<bool>,
}

impl Dispatcher {
    async fn state(&self, ctx: &serenity::client::Context) -> Arc<BotState> {
        self.state
            .get_or_init(|| async {
                let mut owners = self.owner_ids.clone();
                if owners.is_empty() {
                    match ctx.http.get_current_application_info().await {
                        Ok(info) => {
                            if let Some(team) = info.team {
                                owners.extend(team.members.iter().map(|m| m.user.id));
                            } else if let Some(owner) = info.owner {
                                owners.push(owner.id);
                            }
                        }
                        Err(e) => eprintln!("⚠️  Could not fetch the bot owner: {e}"),
                    }
                }
                let http = crate::http::Http::new(Arc::clone(&ctx.http));
                let cache = crate::cache::Cache::new(Arc::clone(&ctx.cache));
                let mut state = BotState::new(http, cache, owners);
                state.voice = self.voice_manager.clone();
                state.ui = self.ui.clone();
                state.gateway = self.gateway.clone();
                state.command_sync = Some((self.tree.clone(), self.guild_sync));
                Arc::new(state)
            })
            .await
            .clone()
    }

    /// Strip the static command prefix (or a bot mention) from a message.
    fn strip_prefix<'a>(&self, content: &'a str, self_id: Option<UserId>) -> Option<&'a str> {
        self.match_prefixes(
            content,
            std::iter::once(&self.prefix).chain(&self.additional_prefixes),
            self_id,
        )
    }

    /// Strip the longest matching prefix from `prefixes` (or a bot mention).
    fn match_prefixes<'a, 'p>(
        &self,
        content: &'a str,
        prefixes: impl Iterator<Item = &'p String>,
        self_id: Option<UserId>,
    ) -> Option<&'a str> {
        // Prefer longest matches, so `!!` is not consumed as `!`.
        let matched = prefixes
            .filter(|prefix| !prefix.is_empty())
            .filter(|prefix| {
                content.get(..prefix.len()).is_some_and(|head| {
                    if self.case_insensitive {
                        head.to_lowercase() == prefix.to_lowercase()
                    } else {
                        head == prefix.as_str()
                    }
                })
            })
            .max_by_key(|prefix| prefix.len());
        if let Some(prefix) = matched {
            return Some(&content[prefix.len()..]);
        }
        if self.mention_prefix {
            if let Some(id) = self_id {
                for mention in [format!("<@{id}>"), format!("<@!{id}>")] {
                    if let Some(rest) = content.strip_prefix(mention.as_str()) {
                        return Some(rest);
                    }
                }
            }
        }
        None
    }

    fn key(&self, name: &str) -> String {
        if self.case_insensitive {
            name.to_lowercase()
        } else {
            name.to_owned()
        }
    }

    /// Sync application commands; returns whether every scope was
    /// written, so the caller can retry after a failure instead of
    /// treating the sync as done.
    async fn sync_slash(&self, ctx: &serenity::client::Context) -> bool {
        let http = crate::http::Http::new(Arc::clone(&ctx.http));
        let result = clear_then_sync(
            self.clear_commands_before_sync,
            || CommandTree::clear_all(&http, self.guild_sync),
            || self.tree.sync_all(&http, self.guild_sync),
        )
        .await;
        match result {
            Ok((cleared, written)) => {
                if let Some(scopes) = cleared {
                    eprintln!("Cleared application-command scopes: {scopes:?}");
                }
                for (target, count) in written {
                    let scope =
                        target.map_or_else(|| "global".to_owned(), |id| format!("guild {id}"));
                    eprintln!("Synced {count} application commands ({scope})");
                }
                true
            }
            Err(error) => {
                eprintln!("Application-command synchronization failed: {error}");
                false
            }
        }
    }

    /// Invoke a prefix command with full hook chain:
    /// global checks → cog_check → command checks → prepare arguments →
    /// global before_invoke → cog_before_invoke → cooldown → command callback →
    /// cog_after_invoke → global after_invoke
    /// Error handling: command error_handler → cog_error → global on_error → default_error_reply
    async fn invoke_prefix_command(&self, cmd: Command, cmd_ctx: Context) {
        let invoked_with = cmd_ctx.invoked_with.clone();

        // Run global checks
        for check in &self.global_checks {
            if let Err(err) = check.run(&cmd_ctx).await {
                Self::handle_command_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &invoked_with,
                )
                .await;
                return;
            }
        }

        // Run cog check
        if let Some(cog_check) = &cmd.cog_check {
            if let Err(err) = cog_check(cmd_ctx.clone()).await {
                Self::handle_command_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &invoked_with,
                )
                .await;
                return;
            }
        }

        // Run command checks
        for check in &cmd.checks {
            if let Err(err) = check.run(&cmd_ctx).await {
                Self::handle_command_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &invoked_with,
                )
                .await;
                return;
            }
        }

        // Concurrency permit, in discord.py's order (checks → permit
        // → parsing → cooldown → before hooks → callback): a fail-fast
        // rejection never consumes a cooldown use, and before hooks
        // never run for an invocation rejected up front.
        let _permit = match cmd.acquire_permit(&cmd_ctx).await {
            Ok(permit) => permit,
            Err(err) => {
                Self::handle_command_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &invoked_with,
                )
                .await;
                return;
            }
        };

        let prepared = match (cmd.prepare)(cmd_ctx.clone()).await {
            Ok(prepared) => prepared,
            Err(err) => {
                Self::handle_command_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &invoked_with,
                )
                .await;
                return;
            }
        };

        // Cooldown after parsing, before any before_invoke hook
        // (discord.py order), so a rejected invocation runs no hooks.
        if let Err(err) = cmd.consume_cooldown(&cmd_ctx).await {
            Self::handle_command_error(
                &self.messages,
                &self.on_error,
                &cmd.cog_error,
                &cmd.error_handler,
                cmd_ctx,
                err,
                &invoked_with,
            )
            .await;
            return;
        }

        // Global before_invoke
        if let Some(before) = &self.before_invoke {
            if let Err(err) = before(cmd_ctx.clone()).await {
                Self::handle_command_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &invoked_with,
                )
                .await;
                return;
            }
        }

        // Cog before_invoke
        if let Some(cog_before) = &cmd.cog_before_invoke {
            if let Err(err) = cog_before(cmd_ctx.clone()).await {
                Self::handle_command_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &invoked_with,
                )
                .await;
                return;
            }
        }

        let result = prepared.await;
        // Release the permit before after hooks, like discord.py.
        drop(_permit);

        // Cog after_invoke
        if let Some(cog_after) = &cmd.cog_after_invoke {
            let _ = cog_after(cmd_ctx.clone(), result.clone()).await;
        }

        // Global after_invoke
        if let Some(after) = &self.after_invoke {
            let _ = after(cmd_ctx.clone(), result.clone()).await;
        }

        // Handle error if command failed
        if let Err(err) = result {
            Self::handle_command_error(
                &self.messages,
                &self.on_error,
                &cmd.cog_error,
                &cmd.error_handler,
                cmd_ctx,
                err,
                &invoked_with,
            )
            .await;
        }
    }

    /// Invoke a slash command with full hook chain (similar to prefix).
    async fn invoke_slash_command(
        &self,
        ctx: serenity::client::Context,
        inter: CommandInteraction,
        cmd: SlashCommand,
        state: Arc<BotState>,
    ) -> bool {
        let name = inter.data.name.clone();
        let cmd_ctx = Context::new_slash(inter.clone(), state, ctx.clone());

        // Run global checks
        for check in &self.global_checks {
            if let Err(err) = check.run(&cmd_ctx).await {
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &name,
                )
                .await;
                return false;
            }
        }

        // Run cog check
        if let Some(cog_check) = &cmd.cog_check {
            if let Err(err) = cog_check(cmd_ctx.clone()).await {
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &name,
                )
                .await;
                return false;
            }
        }

        // Run command checks
        for check in &cmd.checks {
            if let Err(err) = check.run(&cmd_ctx).await {
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &name,
                )
                .await;
                return false;
            }
        }

        // Reject malformed/stale payloads before hooks or cooldown consumption.
        if let Err(err) = cmd.validate_options(&cmd_ctx) {
            Self::handle_slash_error(
                &self.messages,
                &self.on_error,
                &cmd.cog_error,
                &cmd.error_handler,
                cmd_ctx,
                err,
                &name,
            )
            .await;
            return false;
        }

        // Concurrency permit, in discord.py's order (checks →
        // permit → cooldown → before hooks → callback). With
        // wait = true the helper defers the interaction before
        // queueing, so a long wait cannot pass the 3-second window.
        let _permit = match cmd.acquire_permit(&cmd_ctx).await {
            Ok(permit) => permit,
            Err(err) => {
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &name,
                )
                .await;
                return false;
            }
        };

        // Cooldown before any before_invoke hook (discord.py order),
        // so a rejected invocation runs no hooks.
        if let Some(cd) = &cmd.cooldown {
            if let Err(err) = cd
                .check(
                    cmd_ctx.author().id,
                    cmd_ctx.channel_id(),
                    cmd_ctx.guild_id(),
                )
                .await
            {
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &name,
                )
                .await;
                return false;
            }
        }

        // Global before_invoke
        if let Some(before) = &self.before_invoke {
            if let Err(err) = before(cmd_ctx.clone()).await {
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &name,
                )
                .await;
                return false;
            }
        }

        // Cog before_invoke
        if let Some(cog_before) = &cmd.cog_before_invoke {
            if let Err(err) = cog_before(cmd_ctx.clone()).await {
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &cmd.cog_error,
                    &cmd.error_handler,
                    cmd_ctx,
                    err,
                    &name,
                )
                .await;
                return false;
            }
        }

        // Execute command
        let result = (cmd.callback)(cmd_ctx.clone()).await;
        // Release the permit before after hooks, like discord.py.
        drop(_permit);

        // Cog after_invoke
        if let Some(cog_after) = &cmd.cog_after_invoke {
            let _ = cog_after(cmd_ctx.clone(), result.clone()).await;
        }

        // Global after_invoke
        if let Some(after) = &self.after_invoke {
            let _ = after(cmd_ctx.clone(), result.clone()).await;
        }

        // Handle error if command failed. The raw event handler is only a
        // fallback for successful callbacks that intentionally left the
        // interaction unanswered.
        let callback_succeeded = result.is_ok();
        if let Err(err) = result {
            Self::handle_slash_error(
                &self.messages,
                &self.on_error,
                &cmd.cog_error,
                &cmd.error_handler,
                cmd_ctx.clone(),
                err,
                &name,
            )
            .await;
        }

        callback_succeeded && !cmd_ctx.responded.load(Ordering::SeqCst)
    }

    async fn handle_command_error(
        messages: &FrameworkMessages,
        on_error: &Option<CommandErrorHandler>,
        cog_error: &Option<CommandErrorHandler>,
        cmd_error_handler: &Option<CommandErrorHandler>,
        cmd_ctx: Context,
        err: Error,
        invoked_with: &str,
    ) {
        // Try command error handler
        if let Some(handler) = cmd_error_handler {
            if handler(cmd_ctx.clone(), err.clone()).await.is_ok() {
                return; // Handled
            }
        }

        // Try cog error handler
        if let Some(handler) = cog_error {
            if handler(cmd_ctx.clone(), err.clone()).await.is_ok() {
                return; // Handled
            }
        }

        // Try global error handler
        if let Some(handler) = on_error {
            if handler(cmd_ctx.clone(), err.clone()).await.is_ok() {
                return; // Handled
            }
        }

        // Default error reply
        if let Some(text) = default_error_reply(messages, &err, invoked_with) {
            let _ = cmd_ctx.send_ephemeral(text).await;
        }
    }

    async fn handle_slash_error(
        messages: &FrameworkMessages,
        on_error: &Option<CommandErrorHandler>,
        cog_error: &Option<CommandErrorHandler>,
        cmd_error_handler: &Option<CommandErrorHandler>,
        cmd_ctx: Context,
        err: Error,
        name: &str,
    ) {
        // Try command error handler
        if let Some(handler) = cmd_error_handler {
            if handler(cmd_ctx.clone(), err.clone()).await.is_ok() {
                return; // Handled
            }
        }

        // Try cog error handler
        if let Some(handler) = cog_error {
            if handler(cmd_ctx.clone(), err.clone()).await.is_ok() {
                return; // Handled
            }
        }

        // Try global error handler
        if let Some(handler) = on_error {
            if handler(cmd_ctx.clone(), err.clone()).await.is_ok() {
                return; // Handled
            }
        }

        // Default error reply
        if let Some(text) = default_error_reply(messages, &err, name) {
            let _ = cmd_ctx.send_ephemeral(text).await;
        }
    }
}

#[async_trait]
impl serenity::client::EventHandler for Dispatcher {
    async fn ready(&self, ctx: serenity::client::Context, ready: Ready) {
        let state = self.state(&ctx).await;
        state.set_self_id(ready.user.id).await;
        eprintln!(
            "✅ Logged in as {} (prefix '{}', shard {})",
            ready.user.name, self.prefix, ctx.shard_id
        );

        // Mark as synced only after a successful sync, so a failed
        // attempt is retried on the next reconnect.
        if !self.synced.load(Ordering::SeqCst) && self.sync_slash(&ctx).await {
            self.synced.store(true, Ordering::SeqCst);
        }
        for task in &self.tasks {
            task.ready(state.clone(), self.task_signal.clone()).await;
        }
        if let Some(handler) = &self.user_event_handler {
            handler.ready(ctx, ready).await;
        }
    }

    async fn message(&self, ctx: serenity::client::Context, msg: Message) {
        if self.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        let state = self.state(&ctx).await;
        state.messages.dispatch(&msg);
        // Preserve framework behavior while making the raw message event
        // available for non-command messages as well.
        if let Some(handler) = &self.user_event_handler {
            handler.message(ctx.clone(), msg.clone()).await;
        }
        if msg.author.bot {
            return;
        }

        let self_id = *state.self_id.read().await;
        let stripped = if let Some(resolver) = &self.dynamic_prefix {
            let candidates = resolver(msg.clone()).await;
            self.match_prefixes(&msg.content, candidates.iter(), self_id)
        } else {
            self.strip_prefix(&msg.content, self_id)
        };
        let Some(after_prefix) = stripped else {
            return;
        };

        let after_prefix = after_prefix.trim_start();
        let (name, rest) = after_prefix
            .split_once(char::is_whitespace)
            .unwrap_or((after_prefix, ""));
        if name.is_empty() {
            return;
        }
        let lookup = self.key(name);

        // Resolve the command (cloned so the registry lock is not held while it runs).
        let (cmd, args, invoked_with) = {
            let reg = self.registry.read().await;
            if let Some(group) = reg.groups.get(&lookup) {
                let rest = rest.trim_start();
                let (sub, sub_args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                match group
                    .get_command(&self.key(sub))
                    .or_else(|| group.get_command(sub))
                {
                    Some(cmd) => (
                        cmd.clone(),
                        sub_args.trim().to_owned(),
                        format!("{name} {sub}"),
                    ),
                    None => {
                        let text = group_command_listing(&self.messages, &self.prefix, group);
                        drop(reg);
                        let _ = msg.channel_id.say(&ctx.http, text).await;
                        return;
                    }
                }
            } else if let Some(cmd) = reg.commands.get(&lookup) {
                (cmd.clone(), rest.trim().to_owned(), name.to_owned())
            } else {
                // Unknown command: suggest the closest visible name, if any
                // (Section 16); otherwise stay silent (DESIGN.md §9).
                let suggestion = {
                    let mut names: Vec<&str> = reg
                        .commands
                        .values()
                        .filter(|cmd| !cmd.hidden && cmd.enabled)
                        .map(|cmd| cmd.name.as_str())
                        .collect();
                    names.extend(
                        reg.groups
                            .values()
                            .filter(|group| group.commands().any(|cmd| !cmd.hidden && cmd.enabled))
                            .map(|group| group.name.as_str()),
                    );
                    names.sort_unstable();
                    names.dedup();
                    closest_command_name(name, &names, self.case_insensitive).map(str::to_owned)
                };
                if let Some(suggestion) = suggestion {
                    let text = FrameworkMessages::render(
                        &self.messages.unknown_command,
                        &[
                            ("prefix", &self.prefix),
                            ("command", name),
                            ("suggestion", &suggestion),
                        ],
                    );
                    drop(reg);
                    let _ = msg.channel_id.say(&ctx.http, text).await;
                }
                return;
            }
        };

        if !cmd.enabled {
            return;
        }

        // Use full invocation chain with hooks
        let cmd_ctx = Context::new_prefix(msg, args, invoked_with, state, ctx.http, ctx.cache)
            .with_shard(ctx.shard_id, ctx.shard);
        self.invoke_prefix_command(cmd, cmd_ctx).await;
    }

    async fn resume(&self, ctx: serenity::client::Context, event: crate::model::ResumedEvent) {
        if let Some(handler) = &self.user_event_handler {
            handler.resume(ctx, event).await;
        }
    }

    async fn cache_ready(
        &self,
        ctx: serenity::client::Context,
        guilds: Vec<crate::model::GuildId>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.cache_ready(ctx, guilds).await;
        }
    }

    async fn shards_ready(&self, ctx: serenity::client::Context, total_shards: u32) {
        if let Some(handler) = &self.user_event_handler {
            handler.shards_ready(ctx, total_shards).await;
        }
    }

    async fn shard_stage_update(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::ShardStageUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.shard_stage_update(ctx, event).await;
        }
    }

    async fn channel_create(
        &self,
        ctx: serenity::client::Context,
        channel: crate::model::GuildChannel,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.channel_create(ctx, channel).await;
        }
    }

    async fn category_create(
        &self,
        ctx: serenity::client::Context,
        category: crate::model::GuildChannel,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.category_create(ctx, category).await;
        }
    }

    async fn category_delete(
        &self,
        ctx: serenity::client::Context,
        category: crate::model::GuildChannel,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.category_delete(ctx, category).await;
        }
    }

    async fn channel_delete(
        &self,
        ctx: serenity::client::Context,
        channel: crate::model::GuildChannel,
        messages: Option<Vec<crate::model::Message>>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.channel_delete(ctx, channel, messages).await;
        }
    }

    async fn channel_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<crate::model::GuildChannel>,
        new: crate::model::GuildChannel,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.channel_update(ctx, old, new).await;
        }
    }

    async fn channel_pins_update(
        &self,
        ctx: serenity::client::Context,
        pin: crate::model::ChannelPinsUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.channel_pins_update(ctx, pin).await;
        }
    }

    async fn guild_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<crate::model::Guild>,
        new: crate::model::PartialGuild,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_update(ctx, old, new).await;
        }
    }

    async fn guild_ban_addition(
        &self,
        ctx: serenity::client::Context,
        guild_id: crate::model::GuildId,
        banned_user: crate::model::User,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_ban_addition(ctx, guild_id, banned_user).await;
        }
    }

    async fn guild_ban_removal(
        &self,
        ctx: serenity::client::Context,
        guild_id: crate::model::GuildId,
        unbanned_user: crate::model::User,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_ban_removal(ctx, guild_id, unbanned_user)
                .await;
        }
    }

    async fn guild_emojis_update(
        &self,
        ctx: serenity::client::Context,
        guild_id: crate::model::GuildId,
        current_state: std::collections::HashMap<crate::model::EmojiId, crate::model::Emoji>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_emojis_update(ctx, guild_id, current_state)
                .await;
        }
    }

    async fn guild_stickers_update(
        &self,
        ctx: serenity::client::Context,
        guild_id: crate::model::GuildId,
        current_state: std::collections::HashMap<crate::model::StickerId, crate::model::Sticker>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_stickers_update(ctx, guild_id, current_state)
                .await;
        }
    }

    async fn guild_integrations_update(
        &self,
        ctx: serenity::client::Context,
        guild_id: crate::model::GuildId,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_integrations_update(ctx, guild_id).await;
        }
    }

    async fn guild_members_chunk(
        &self,
        ctx: serenity::client::Context,
        chunk: crate::model::GuildMembersChunkEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_members_chunk(ctx, chunk).await;
        }
    }

    async fn guild_role_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<crate::model::Role>,
        new: crate::model::Role,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_role_update(ctx, old, new).await;
        }
    }

    async fn guild_audit_log_entry_create(
        &self,
        ctx: serenity::client::Context,
        entry: crate::model::AuditLogEntry,
        guild_id: crate::model::GuildId,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_audit_log_entry_create(ctx, entry, guild_id)
                .await;
        }
    }

    async fn integration_create(
        &self,
        ctx: serenity::client::Context,
        integration: crate::model::Integration,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.integration_create(ctx, integration).await;
        }
    }

    async fn integration_update(
        &self,
        ctx: serenity::client::Context,
        integration: crate::model::Integration,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.integration_update(ctx, integration).await;
        }
    }

    async fn integration_delete(
        &self,
        ctx: serenity::client::Context,
        integration_id: crate::model::IntegrationId,
        guild_id: crate::model::GuildId,
        application_id: Option<crate::model::ApplicationId>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .integration_delete(ctx, integration_id, guild_id, application_id)
                .await;
        }
    }

    async fn webhook_update(
        &self,
        ctx: serenity::client::Context,
        guild_id: crate::model::GuildId,
        belongs_to_channel_id: crate::model::ChannelId,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .webhook_update(ctx, guild_id, belongs_to_channel_id)
                .await;
        }
    }

    async fn presence_update(
        &self,
        ctx: serenity::client::Context,
        new_data: crate::model::Presence,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.presence_update(ctx, new_data).await;
        }
    }

    async fn presence_replace(
        &self,
        ctx: serenity::client::Context,
        presences: Vec<crate::model::Presence>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.presence_replace(ctx, presences).await;
        }
    }

    async fn typing_start(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::TypingStartEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.typing_start(ctx, event).await;
        }
    }

    async fn user_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<crate::model::CurrentUser>,
        new: crate::model::CurrentUser,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.user_update(ctx, old, new).await;
        }
    }

    async fn message_delete_bulk(
        &self,
        ctx: serenity::client::Context,
        channel_id: crate::model::ChannelId,
        multiple_deleted_messages_ids: Vec<crate::model::MessageId>,
        guild_id: Option<crate::model::GuildId>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .message_delete_bulk(ctx, channel_id, multiple_deleted_messages_ids, guild_id)
                .await;
        }
    }

    async fn reaction_remove_all(
        &self,
        ctx: serenity::client::Context,
        channel_id: crate::model::ChannelId,
        removed_from_message_id: crate::model::MessageId,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .reaction_remove_all(ctx, channel_id, removed_from_message_id)
                .await;
        }
    }

    async fn reaction_remove_emoji(
        &self,
        ctx: serenity::client::Context,
        removed_reactions: crate::model::Reaction,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.reaction_remove_emoji(ctx, removed_reactions).await;
        }
    }

    async fn poll_vote_add(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::MessagePollVoteAddEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.poll_vote_add(ctx, event).await;
        }
    }

    async fn poll_vote_remove(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::MessagePollVoteRemoveEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.poll_vote_remove(ctx, event).await;
        }
    }

    async fn command_permissions_update(
        &self,
        ctx: serenity::client::Context,
        permission: crate::model::CommandPermissions,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.command_permissions_update(ctx, permission).await;
        }
    }

    async fn thread_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<crate::model::GuildChannel>,
        new: crate::model::GuildChannel,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.thread_update(ctx, old, new).await;
        }
    }

    async fn thread_list_sync(
        &self,
        ctx: serenity::client::Context,
        thread_list_sync: crate::model::ThreadListSyncEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.thread_list_sync(ctx, thread_list_sync).await;
        }
    }

    async fn thread_member_update(
        &self,
        ctx: serenity::client::Context,
        thread_member: crate::model::ThreadMember,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.thread_member_update(ctx, thread_member).await;
        }
    }

    async fn thread_members_update(
        &self,
        ctx: serenity::client::Context,
        thread_members_update: crate::model::ThreadMembersUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .thread_members_update(ctx, thread_members_update)
                .await;
        }
    }

    async fn guild_scheduled_event_create(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::ScheduledEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_scheduled_event_create(ctx, event).await;
        }
    }

    async fn guild_scheduled_event_update(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::ScheduledEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_scheduled_event_update(ctx, event).await;
        }
    }

    async fn guild_scheduled_event_delete(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::ScheduledEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_scheduled_event_delete(ctx, event).await;
        }
    }

    async fn guild_scheduled_event_user_add(
        &self,
        ctx: serenity::client::Context,
        subscribed: crate::model::GuildScheduledEventUserAddEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_scheduled_event_user_add(ctx, subscribed)
                .await;
        }
    }

    async fn guild_scheduled_event_user_remove(
        &self,
        ctx: serenity::client::Context,
        unsubscribed: crate::model::GuildScheduledEventUserRemoveEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_scheduled_event_user_remove(ctx, unsubscribed)
                .await;
        }
    }

    async fn stage_instance_create(
        &self,
        ctx: serenity::client::Context,
        stage_instance: crate::model::StageInstance,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.stage_instance_create(ctx, stage_instance).await;
        }
    }

    async fn stage_instance_update(
        &self,
        ctx: serenity::client::Context,
        stage_instance: crate::model::StageInstance,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.stage_instance_update(ctx, stage_instance).await;
        }
    }

    async fn stage_instance_delete(
        &self,
        ctx: serenity::client::Context,
        stage_instance: crate::model::StageInstance,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.stage_instance_delete(ctx, stage_instance).await;
        }
    }

    async fn soundboard_sounds(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::SoundboardSoundsEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.soundboard_sounds(ctx, event).await;
        }
    }

    async fn soundboard_sound_create(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::SoundboardSoundCreateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.soundboard_sound_create(ctx, event).await;
        }
    }

    async fn soundboard_sound_update(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::SoundboardSoundUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.soundboard_sound_update(ctx, event).await;
        }
    }

    async fn soundboard_sounds_update(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::SoundboardSoundsUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.soundboard_sounds_update(ctx, event).await;
        }
    }

    async fn soundboard_sound_delete(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::SoundboardSoundDeleteEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.soundboard_sound_delete(ctx, event).await;
        }
    }

    async fn voice_server_update(
        &self,
        ctx: serenity::client::Context,
        event: crate::model::VoiceServerUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.voice_server_update(ctx, event).await;
        }
    }

    async fn voice_channel_status_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<String>,
        status: Option<String>,
        id: crate::model::ChannelId,
        guild_id: crate::model::GuildId,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .voice_channel_status_update(ctx, old, status, id, guild_id)
                .await;
        }
    }

    async fn entitlement_create(
        &self,
        ctx: serenity::client::Context,
        entitlement: crate::model::Entitlement,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.entitlement_create(ctx, entitlement).await;
        }
    }

    async fn entitlement_update(
        &self,
        ctx: serenity::client::Context,
        entitlement: crate::model::Entitlement,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.entitlement_update(ctx, entitlement).await;
        }
    }

    async fn entitlement_delete(
        &self,
        ctx: serenity::client::Context,
        entitlement: crate::model::Entitlement,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.entitlement_delete(ctx, entitlement).await;
        }
    }

    async fn interaction_create(&self, ctx: serenity::client::Context, interaction: Interaction) {
        if self.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        let state = self.state(&ctx).await;
        if let Interaction::Autocomplete(mut autocomplete) = interaction.clone() {
            use crate::app_commands::autocomplete::{focused_parameter, response, run_provider};
            let mut choices = Vec::new();
            // Suggestions are a separate interaction: never run command checks,
            // before/after hooks, cooldown, or the normal command callback.
            if let Ok(command) =
                self.tree
                    .route_partial(autocomplete.guild_id, &mut autocomplete.data, true)
            {
                if let Ok((parameter, partial)) = focused_parameter(&command, &autocomplete.data) {
                    if let Some(provider) = &parameter.autocomplete {
                        let callback = provider.0.clone();
                        let provider_ctx =
                            Context::new_slash(autocomplete.clone(), state, ctx.clone());
                        choices = run_provider(
                            async move { callback(provider_ctx, partial).await },
                            parameter,
                        )
                        .await;
                    }
                }
            }
            let reply =
                serenity::builder::CreateInteractionResponse::Autocomplete(response(choices));
            if let Err(error) = autocomplete.create_response(&ctx.http, reply).await {
                tracing::warn!(%error, "autocomplete response failed");
            }
            return;
        }
        let ui_result = match &interaction {
            Interaction::Component(component) => {
                state
                    .ui
                    .dispatch_component(component.clone(), state.clone(), ctx.clone())
                    .await
            }
            Interaction::Modal(modal) => state.ui.dispatch_modal(modal.clone(), ctx.clone()).await,
            _ => Ok(false),
        };
        match ui_result {
            Ok(true) => return,
            Err(error) => {
                tracing::error!(%error, "UI interaction failed");
                return;
            }
            Ok(false) => {}
        }
        let Interaction::Command(mut inter) = interaction.clone() else {
            if let Some(handler) = &self.user_event_handler {
                handler.interaction_create(ctx, interaction).await;
            }
            return;
        };

        if matches!(
            inter.data.kind,
            serenity::model::application::CommandType::User
                | serenity::model::application::CommandType::Message
        ) {
            let menu = self.tree.context_menu(inter.guild_id, &inter.data);
            let name = inter.data.name.clone();
            let command_ctx = Context::new_slash(inter, state, ctx);
            let result = match menu {
                Some(menu) => menu.invoke(command_ctx.clone()).await,
                None => Err(ConversionError::ParseFailed {
                    input: name.clone(),
                    target_type: "context menu",
                    reason: "menu no longer registered".into(),
                }
                .into()),
            };
            if let Err(error) = result {
                let handler = menu.and_then(|menu| menu.error_handler.clone());
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &None,
                    &handler,
                    command_ctx,
                    error,
                    &name,
                )
                .await;
            }
            return;
        }

        let cmd = match self.tree.route(inter.guild_id, &mut inter.data) {
            Ok(command) => command,
            Err(error) => {
                let name = inter.data.name.clone();
                let command_ctx = Context::new_slash(inter, state, ctx.clone());
                Self::handle_slash_error(
                    &self.messages,
                    &self.on_error,
                    &None,
                    &None,
                    command_ctx,
                    error,
                    &name,
                )
                .await;
                return;
            }
        };

        let state = self.state(&ctx).await;
        // Run the framework command first. Forward an unanswered interaction
        // to the user handler so applications can implement raw slash replies;
        // component and modal interactions are forwarded above.
        let unanswered = self
            .invoke_slash_command(ctx.clone(), inter, cmd, state)
            .await;
        if unanswered {
            if let Some(handler) = &self.user_event_handler {
                handler.interaction_create(ctx, interaction).await;
            }
        }
    }

    async fn reaction_add(&self, ctx: serenity::client::Context, reaction: crate::model::Reaction) {
        self.state(&ctx).await.reactions.dispatch(&reaction);
        if let Some(handler) = &self.user_event_handler {
            handler.reaction_add(ctx, reaction).await;
        }
    }

    async fn reaction_remove(
        &self,
        ctx: serenity::client::Context,
        reaction: crate::model::Reaction,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.reaction_remove(ctx, reaction).await;
        }
    }

    async fn voice_state_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<crate::model::VoiceState>,
        new: crate::model::VoiceState,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.voice_state_update(ctx, old, new).await;
        }
    }

    async fn auto_moderation_rule_create(
        &self,
        ctx: serenity::client::Context,
        rule: crate::model::AutoModRule,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.auto_moderation_rule_create(ctx, rule).await;
        }
    }

    async fn auto_moderation_rule_update(
        &self,
        ctx: serenity::client::Context,
        rule: crate::model::AutoModRule,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.auto_moderation_rule_update(ctx, rule).await;
        }
    }

    async fn auto_moderation_rule_delete(
        &self,
        ctx: serenity::client::Context,
        rule: crate::model::AutoModRule,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.auto_moderation_rule_delete(ctx, rule).await;
        }
    }

    async fn auto_moderation_action_execution(
        &self,
        ctx: serenity::client::Context,
        execution: crate::model::AutoModActionExecution,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .auto_moderation_action_execution(ctx, execution)
                .await;
        }
    }

    // Forward other events to user-defined handler
    async fn message_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<Message>,
        new: Option<Message>,
        event: MessageUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.message_update(ctx, old, new, event).await;
        }
    }

    async fn message_delete(
        &self,
        ctx: serenity::client::Context,
        channel_id: ChannelId,
        message_id: MessageId,
        guild_id: Option<GuildId>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .message_delete(ctx, channel_id, message_id, guild_id)
                .await;
        }
    }

    async fn guild_create(
        &self,
        ctx: serenity::client::Context,
        guild: Guild,
        is_new: Option<bool>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_create(ctx, guild, is_new).await;
        }
    }

    async fn guild_delete(
        &self,
        ctx: serenity::client::Context,
        incomplete: UnavailableGuild,
        full: Option<Guild>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_delete(ctx, incomplete, full).await;
        }
    }

    async fn guild_member_addition(&self, ctx: serenity::client::Context, member: Member) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_member_addition(ctx, member).await;
        }
    }

    async fn guild_member_removal(
        &self,
        ctx: serenity::client::Context,
        guild_id: GuildId,
        user: User,
        member_data: Option<Member>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_member_removal(ctx, guild_id, user, member_data)
                .await;
        }
    }

    async fn guild_member_update(
        &self,
        ctx: serenity::client::Context,
        old: Option<Member>,
        new: Option<Member>,
        event: GuildMemberUpdateEvent,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_member_update(ctx, old, new, event).await;
        }
    }

    async fn guild_role_create(&self, ctx: serenity::client::Context, new: Role) {
        if let Some(handler) = &self.user_event_handler {
            handler.guild_role_create(ctx, new).await;
        }
    }

    async fn guild_role_delete(
        &self,
        ctx: serenity::client::Context,
        guild_id: GuildId,
        removed_role_id: RoleId,
        removed_role: Option<Role>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler
                .guild_role_delete(ctx, guild_id, removed_role_id, removed_role)
                .await;
        }
    }

    async fn invite_create(&self, ctx: serenity::client::Context, invite: InviteCreateEvent) {
        if let Some(handler) = &self.user_event_handler {
            handler.invite_create(ctx, invite).await;
        }
    }

    async fn invite_delete(&self, ctx: serenity::client::Context, invite: InviteDeleteEvent) {
        if let Some(handler) = &self.user_event_handler {
            handler.invite_delete(ctx, invite).await;
        }
    }

    async fn thread_create(&self, ctx: serenity::client::Context, thread: GuildChannel) {
        if let Some(handler) = &self.user_event_handler {
            handler.thread_create(ctx, thread).await;
        }
    }

    async fn thread_delete(
        &self,
        ctx: serenity::client::Context,
        thread: PartialGuildChannel,
        full_thread: Option<GuildChannel>,
    ) {
        if let Some(handler) = &self.user_event_handler {
            handler.thread_delete(ctx, thread, full_thread).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cog_unloads_before_detaching_and_keeps_unrelated_registrations() {
        use crate::app_commands::{ContextMenuCommand, ContextMenuKind, SlashCommandGroup};
        struct Listener(#[allow(dead_code)] Arc<()>);
        impl GatewayEventHandler for Listener {}
        struct Fixture {
            registry: Arc<RwLock<Registry>>,
            listener: Arc<()>,
            unloaded: Arc<AtomicBool>,
        }
        fn leaf(name: &str) -> SlashCommand {
            SlashCommand::builder(name, "Sample", Arc::new(|_| Box::pin(async { Ok(()) }))).build()
        }
        impl Cog for Fixture {
            fn name(&self) -> &str {
                "fixture"
            }
            fn register<'a>(
                self: Arc<Self>,
                bot: &'a mut Bot,
            ) -> std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
                Box::pin(async move {
                    bot.add_command(
                        Command::builder("owned", Arc::new(|_| Box::pin(async { Ok(()) })))
                            .alias("alias")
                            .build(),
                    )
                    .await?;
                    bot.add_listener(Listener(self.listener.clone()));
                    bot.add_slash({
                        let mut cmd = leaf("owned");
                        cmd.guild_id = Some(GuildId::new(42));
                        cmd
                    })?;
                    bot.app_commands_mut()
                        .add_group_command(None, "shared", leaf("owned"))?;
                    bot.add_context_menu(ContextMenuCommand::new(
                        "Owned",
                        ContextMenuKind::User,
                        Arc::new(|_| Box::pin(async { Ok(()) })),
                    ))
                })
            }
            fn on_unload(&self) -> std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
                Box::pin(async move {
                    assert!(self.registry.read().await.commands.contains_key("alias"));
                    assert_eq!(Arc::strong_count(&self.listener), 3);
                    self.unloaded.store(true, Ordering::SeqCst);
                    Ok(())
                })
            }
        }
        let mut bot = Bot::new("!");
        let mut group = SlashCommandGroup::new("shared", "Mixed ownership");
        group.add_command(leaf("kept")).unwrap();
        bot.add_slash_group(group).unwrap();
        let listener = Arc::new(());
        let unloaded = Arc::new(AtomicBool::new(false));
        let registry = bot.registry.clone();
        let fixture = || Fixture {
            registry: registry.clone(),
            listener: listener.clone(),
            unloaded: unloaded.clone(),
        };
        bot.add_cog(fixture()).await.unwrap();
        assert!(matches!(
            bot.add_cog(fixture()).await,
            Err(Error::Registration(RegistrationError::DuplicateCog { .. }))
        ));
        bot.remove_cog("fixture").await.unwrap();
        assert!(unloaded.load(Ordering::SeqCst));
        assert!(bot.get_command("owned").await.is_none());
        assert!(bot.get_command("alias").await.is_none());
        assert!(bot.listeners.is_empty());
        assert_eq!(Arc::strong_count(&listener), 1);
        let group = bot.tree.get_group("shared").unwrap();
        assert!(group.get_command("kept").is_some());
        assert!(group.get_command("owned").is_none());
        let plan = bot.tree.sync_plan(None).unwrap();
        assert_eq!(plan[&None].len(), 1);
        assert!(plan[&Some(GuildId::new(42))].is_empty());
    }

    fn dispatcher(prefix: &str, case_insensitive: bool) -> Dispatcher {
        Dispatcher {
            registry: Arc::new(RwLock::new(Registry::new())),
            tree: Arc::new(CommandTree::new()),
            prefix: prefix.to_owned(),
            additional_prefixes: Vec::new(),
            dynamic_prefix: None,
            voice_manager: None,
            ui: crate::ui::runtime::UiRuntime::default(),
            gateway: crate::client::telemetry::GatewayTelemetry::default(),
            case_insensitive,
            mention_prefix: true,
            owner_ids: vec![],
            guild_sync: None,
            clear_commands_before_sync: false,
            messages: FrameworkMessages::default(),
            shutting_down: Arc::new(AtomicBool::new(false)),
            state: Arc::new(OnceCell::new()),
            synced: AtomicBool::new(false),
            global_checks: Vec::new(),
            before_invoke: None,
            after_invoke: None,
            on_error: None,
            user_event_handler: None,
            tasks: Vec::new(),
            task_signal: tokio::sync::watch::channel(false).1,
        }
    }

    #[tokio::test]
    async fn dispatcher_enforces_max_concurrency_for_prefix_commands() {
        use crate::ext::commands::MaxConcurrency;
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

        let entries = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let command = Command::builder(
            "slow",
            Arc::new({
                let entries = entries.clone();
                let started = started.clone();
                let release = release.clone();
                move |_ctx| {
                    let entries = entries.clone();
                    let started = started.clone();
                    let release = release.clone();
                    Box::pin(async move {
                        entries.fetch_add(1, AtomicOrdering::SeqCst);
                        started.notify_one();
                        release.notified().await;
                        Ok(())
                    })
                }
            }),
        )
        .max_concurrency(MaxConcurrency::new(1))
        .build();

        let errors: Arc<std::sync::Mutex<Vec<String>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut dispatcher = dispatcher("!", false);
        dispatcher.on_error = Some(Arc::new({
            let errors = errors.clone();
            move |_ctx, err| {
                let errors = errors.clone();
                Box::pin(async move {
                    errors.lock().unwrap().push(err.to_string());
                    Ok(())
                })
            }
        }));
        let dispatcher = Arc::new(dispatcher);

        // First invocation enters the callback and holds the only slot.
        let first = tokio::spawn({
            let dispatcher = dispatcher.clone();
            let command = command.clone();
            async move {
                dispatcher
                    .invoke_prefix_command(command, prefix_context(""))
                    .await
            }
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
            .await
            .expect("first invocation should reach the callback");

        // Second invocation (same author, same bucket) is rejected
        // fail-fast by the dispatcher and never reaches the callback.
        dispatcher
            .invoke_prefix_command(command.clone(), prefix_context(""))
            .await;
        assert_eq!(entries.load(AtomicOrdering::SeqCst), 1);
        let recorded = errors.lock().unwrap().clone();
        assert!(
            recorded.iter().any(|err| err.contains("concurrent")),
            "expected a MaxConcurrency error, got {recorded:?}"
        );

        release.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(5), first)
            .await
            .expect("first invocation should finish")
            .unwrap();
    }

    fn prefix_context(args: &str) -> Context {
        let http = Arc::new(serenity::http::Http::new("unused-in-offline-tests"));
        let cache = Arc::new(serenity::cache::Cache::default());
        let state = Arc::new(BotState::new(
            crate::http::Http::new(http.clone()),
            crate::cache::Cache::new(cache.clone()),
            vec![],
        ));
        let mut message = Message::default();
        message.author.id = UserId::new(42);
        message.channel_id = crate::model::ChannelId::new(43);
        Context::new_prefix(message, args.into(), "test".into(), state, http, cache)
    }

    #[tokio::test]
    async fn prefix_context_without_a_gateway_has_no_shard_or_latency() {
        let ctx = prefix_context("");
        assert_eq!(ctx.shard_id(), None);
        assert_eq!(ctx.latency().await, None);
    }

    #[derive(Debug, PartialEq, discord_macros::Flags)]
    struct TestFlags {
        label: String,
        max_count: Option<i64>,
        loud: bool,
    }

    #[tokio::test]
    async fn parses_prefix_flags_and_reports_bad_syntax_or_values() {
        use crate::ext::commands::FlagArguments;
        let ctx = prefix_context("");
        let parse = |input| TestFlags::parse_flags(&ctx, input);
        assert_eq!(
            parse(r#"--label "xin chào" --max-count=-2 --loud"#)
                .await
                .unwrap(),
            TestFlags {
                label: "xin chào".into(),
                max_count: Some(-2),
                loud: true
            }
        );
        assert_eq!(
            parse(r#"--label="--quoted value" --loud=false"#)
                .await
                .unwrap(),
            TestFlags {
                label: "--quoted value".into(),
                max_count: None,
                loud: false
            }
        );
        assert_eq!(
            parse(r#"--label "--loud""#).await.unwrap(),
            TestFlags {
                label: "--loud".into(),
                max_count: None,
                loud: false
            }
        );
        for (input, message) in [
            ("", "missing required argument for --label"),
            ("--label", "missing value for --label"),
            ("--label=", "missing value for --label"),
            ("--label --loud", "missing value for --label"),
            ("--unknown x", "unknown flag --unknown"),
            ("--label a --label b", "duplicate flag --label"),
            ("--label a --max-count=nope", "i64"),
            ("--label a --loud=maybe", "bool"),
        ] {
            let err = parse(input).await.unwrap_err();
            assert!(matches!(err, Error::Conversion(_)), "{err}");
            assert!(err.to_string().contains(message), "{err}");
        }
    }

    #[derive(Debug, PartialEq, discord_macros::Choices)]
    enum TestChoice {
        Original,
        #[choice(rename = "đổi tên")]
        Renamed,
    }

    #[discord_macros::command]
    async fn test_greedy(
        ctx: Context,
        choice: TestChoice,
        nums: Vec<i64>,
        #[rest] tail: String,
    ) -> Result<()> {
        match ctx.args() {
            "Original" => {
                assert_eq!(choice, TestChoice::Original);
                assert!(nums.is_empty());
                assert!(tail.is_empty());
            }
            _ => {
                assert_eq!(choice, TestChoice::Renamed);
                assert_eq!(nums, [1, -2, 3]);
                assert_eq!(tail, "\"ghi chú\"  thêm  ");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn prefix_choices_and_greedy_preserve_raw_rest() {
        let command = test_greedy();
        command.invoke(prefix_context("Original")).await.unwrap();
        command
            .invoke(prefix_context(
                "\"đổi tên\"  1\t-2  \"3\"   \"ghi chú\"  thêm  ",
            ))
            .await
            .unwrap();
        assert!(matches!(
            command.invoke(prefix_context("Renamed")).await,
            Err(Error::Conversion(_))
        ));
        assert_eq!(
            crate::ext::commands::rest_after("  \"đổi tên\"\t  \"ghi chú\"  thêm  ", 1),
            "\"ghi chú\"  thêm  "
        );
        assert_eq!(crate::ext::commands::tokenize("a \"\" b"), ["a", "", "b"]);
    }

    static CONVERSIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static HANDLER_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    struct Counted(i64);

    impl crate::ext::commands::Converter for Counted {
        fn convert(
            ctx: &Context,
            input: &str,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Self>> + Send>> {
            CONVERSIONS.fetch_add(1, Ordering::Relaxed);
            let value = <i64 as crate::ext::commands::Converter>::convert(ctx, input);
            Box::pin(async { Ok(Self(value.await?)) })
        }
    }

    #[discord_macros::command(cooldown = "1/day, per = user")]
    async fn test_optional(ctx: Context, value: Option<Counted>) -> Result<()> {
        assert_eq!(value.map(|v| v.0), (!ctx.args().is_empty()).then_some(7));
        HANDLER_CALLS.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    #[tokio::test]
    async fn invalid_optional_reaches_error_handler_without_consuming_cooldown() {
        let mut command = test_optional();
        let errors = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = errors.clone();
        command.error_handler = Some(Arc::new(move |_, err| {
            seen.lock().unwrap().push(err);
            Box::pin(async { Ok(()) })
        }));
        let dispatcher = dispatcher("!", false);
        dispatcher
            .invoke_prefix_command(command.clone(), prefix_context("bad"))
            .await;
        assert_eq!(HANDLER_CALLS.load(Ordering::Relaxed), 0);
        dispatcher
            .invoke_prefix_command(command.clone(), prefix_context("7"))
            .await;
        assert_eq!(CONVERSIONS.load(Ordering::Relaxed), 2);
        assert_eq!(HANDLER_CALLS.load(Ordering::Relaxed), 1);
        dispatcher
            .invoke_prefix_command(command, prefix_context("7"))
            .await;
        assert!(matches!(
            errors.lock().unwrap().as_slice(),
            [Error::Conversion(_), Error::Cooldown(_)]
        ));
        test_optional().invoke(prefix_context("")).await.unwrap();
        assert_eq!(HANDLER_CALLS.load(Ordering::Relaxed), 2);
    }

    #[discord_macros::hybrid(cooldown = "1/day, per = user")]
    async fn optional_hybrid(_ctx: Context, value: Option<i64>) -> Result<()> {
        assert!(value.is_none() || value == Some(7));
        Ok(())
    }

    #[discord_macros::hybrid(cooldown = "1/day, per = user")]
    async fn shared_limit(_ctx: Context) -> Result<()> {
        Ok(())
    }

    #[tokio::test]
    async fn hybrid_prefix_invocation_charges_the_slash_bucket() {
        let mut bot = Bot::new("!");
        bot.add_command(shared_limit()).await.unwrap();
        bot.add_slash(shared_limit_slash()).unwrap();
        let prefix = bot.get_command("shared-limit").await.unwrap();
        let slash = bot.tree.get_command("shared-limit").unwrap();
        prefix.invoke(prefix_context("")).await.unwrap();
        assert!(matches!(
            slash.invoke(prefix_context("")).await,
            Err(Error::Cooldown(_))
        ));
        let mut other_user = prefix_context("");
        other_user.message.as_mut().unwrap().author.id = UserId::new(98765);
        slash.invoke(other_user).await.unwrap();
    }

    struct ParserCog;

    #[discord_macros::cog]
    impl ParserCog {
        #[command(cooldown = "1/day, per = user")]
        async fn cog_flags(&self, _ctx: Context, #[flags] flags: TestFlags) -> Result<()> {
            assert_eq!(flags.label, "hello");
            Ok(())
        }

        #[hybrid(cooldown = "1/day, per = user")]
        async fn cog_optional(&self, _ctx: Context, value: Option<i64>) -> Result<()> {
            assert_eq!(value, Some(7));
            Ok(())
        }
    }

    #[tokio::test]
    async fn inspection_returns_detached_metadata_and_tracks_cog_removal() {
        let mut bot = Bot::new("!");
        let mut command = shared_limit();
        command.aliases.push("limited-alias".into());
        bot.add_command(command).await.unwrap();
        bot.add_slash(shared_limit_slash()).unwrap();
        bot.add_cog(ParserCog).await.unwrap();
        let mut info = bot.get_prefix_command("LIMITED-ALIAS").await.unwrap();
        assert_eq!(info.name, "shared-limit");
        info.name.clear();
        assert_eq!(
            bot.get_prefix_command("shared-limit").await.unwrap().name,
            "shared-limit"
        );
        assert_eq!(
            bot.get_slash_command("shared-limit").unwrap().kind,
            super::super::CommandKind::Slash
        );
        assert_eq!(bot.cogs().len(), 1);
        assert_eq!(bot.get_cog("ParserCog").unwrap().name, "ParserCog");
        let before = bot.commands().await;
        assert_eq!(
            before
                .iter()
                .filter(|info| info.name == "shared-limit")
                .count(),
            2
        );
        bot.remove_cog("ParserCog").await.unwrap();
        assert!(bot.cogs().is_empty());
        assert!(bot.get_prefix_command("cog-flags").await.is_none());
        assert!(before.iter().any(|info| info.name == "cog-flags"));
        assert!(bot.get_cog("ParserCog").is_none());
    }

    #[tokio::test]
    async fn shared_parser_prepares_hybrid_and_cog_commands_before_cooldown() {
        let mut bot = Bot::new("!");
        bot.add_cog(ParserCog).await.unwrap();
        for (command, malformed, valid) in [
            (optional_hybrid(), "oops", "7"),
            (bot.get_command("cog-optional").await.unwrap(), "oops", "7"),
            (
                bot.get_command("cog-flags").await.unwrap(),
                "--label hello --max-count=oops",
                "--label hello",
            ),
        ] {
            assert!(matches!(
                command.invoke(prefix_context(malformed)).await,
                Err(Error::Conversion(_))
            ));
            command.invoke(prefix_context(valid)).await.unwrap();
            assert!(matches!(
                command.invoke(prefix_context(valid)).await,
                Err(Error::Cooldown(_))
            ));
        }
    }

    #[tokio::test]
    async fn manual_prefix_callback_is_not_called_during_preparation() {
        use crate::ext::commands::{Cooldown, CooldownType};
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = calls.clone();
        let command = Command::builder(
            "manual",
            Arc::new(move |_| {
                seen.fetch_add(1, Ordering::Relaxed);
                Box::pin(async { Ok(()) })
            }),
        )
        .cooldown(Cooldown::new(
            1,
            std::time::Duration::from_secs(60),
            CooldownType::User,
        ))
        .build();
        command.invoke(prefix_context("")).await.unwrap();
        assert!(matches!(
            command.invoke(prefix_context("")).await,
            Err(Error::Cooldown(_))
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn strips_prefix() {
        let d = dispatcher("!", true);
        assert_eq!(d.strip_prefix("!ping", None), Some("ping"));
        assert_eq!(d.strip_prefix("hello", None), None);
        assert_eq!(d.strip_prefix("", None), None);
    }

    #[test]
    fn case_insensitive_word_prefix() {
        let d = dispatcher("bot ", true);
        assert_eq!(d.strip_prefix("BOT ping", None), Some("ping"));
        let d = dispatcher("bot ", false);
        assert_eq!(d.strip_prefix("BOT ping", None), None);
    }

    #[test]
    fn non_ascii_content_does_not_panic() {
        // Byte length of the prefix lands inside a multi-byte char.
        let d = dispatcher("ab", true);
        assert_eq!(d.strip_prefix("éclair", None), None);
        assert_eq!(d.strip_prefix("xin chào", None), None);
    }

    #[test]
    fn mention_prefix() {
        let d = dispatcher("!", true);
        let id = UserId::new(42);
        assert_eq!(d.strip_prefix("<@42> ping", Some(id)), Some(" ping"));
        assert_eq!(d.strip_prefix("<@!42> ping", Some(id)), Some(" ping"));
        assert_eq!(d.strip_prefix("<@43> ping", Some(id)), None);
    }

    #[test]
    fn voice_intents_are_opt_in_and_order_independent() {
        let base = Intents::GUILDS;
        assert_eq!(Bot::new("!").intents(base).effective_intents(), base);
        let bot = Bot::new("!").voice(true).intents(base);
        assert!(bot
            .effective_intents()
            .contains(Intents::GUILD_VOICE_STATES));
        assert_eq!(bot.voice(false).effective_intents(), base);
        assert!(Bot::new("!")
            .intents(base)
            .voice(true)
            .effective_intents()
            .contains(Intents::GUILD_VOICE_STATES));
    }

    #[tokio::test]
    async fn disabled_voice_returns_errors_without_network() {
        let bot = Bot::new("!");
        assert!(bot
            .join_voice(GuildId::new(1), ChannelId::new(2))
            .await
            .is_err());
        assert!(bot.leave_voice(GuildId::new(1)).await.is_err());
    }

    #[test]
    fn multiple_prefixes_prefer_longest_and_ignore_empty() {
        let mut d = dispatcher("!", true);
        d.additional_prefixes = vec!["!!".into(), "?".into(), "".into()];
        assert_eq!(d.strip_prefix("!!ping", None), Some("ping"));
        assert_eq!(d.strip_prefix("?ping", None), Some("ping"));
        assert_eq!(d.strip_prefix("ping", None), None);
        let bot = Bot::new("!").prefixes(["", "?", "!!"]);
        assert_eq!(bot.prefix(), "?");
        assert_eq!(bot.additional_prefixes, ["!!"]);
    }

    #[tokio::test]
    async fn default_help_does_not_replace_custom_command() {
        let bot = Bot::new("!");
        let custom = Command::builder("help", Arc::new(|_| Box::pin(async { Ok(()) })))
            .description("custom help")
            .build();
        bot.add_command(custom).await.unwrap();
        bot.add_default_help().await.unwrap();
        assert_eq!(
            bot.get_command("help")
                .await
                .unwrap()
                .description
                .as_deref(),
            Some("custom help")
        );
        let bot = Bot::new("!");
        bot.add_default_help().await.unwrap();
        bot.add_default_help().await.unwrap();
        assert!(bot.get_command("help").await.is_some());
    }

    #[tokio::test]
    async fn help_command_builder_supports_default_custom_and_disabled() {
        let default = Bot::new("!");
        default.install_help_command().await.unwrap();
        assert_eq!(
            default
                .get_command("help")
                .await
                .unwrap()
                .description
                .as_deref(),
            Some("List available commands")
        );

        let custom = Command::builder("custom", Arc::new(|_| Box::pin(async { Ok(()) })))
            .description("configured help")
            .build();
        let configured = Bot::new("!").help_command(Some(custom));
        configured.install_help_command().await.unwrap();
        let installed = configured.get_command("help").await.unwrap();
        assert_eq!(installed.name, "help");
        assert_eq!(installed.description.as_deref(), Some("configured help"));

        let disabled = Bot::new("!").help_command(None);
        disabled.install_help_command().await.unwrap();
        assert!(disabled.get_command("help").await.is_none());
        assert!(disabled.get_group("help").await.is_none());
    }

    #[tokio::test]
    async fn clear_before_sync_preserves_order_and_failure_semantics() {
        let events = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let clear_events = events.clone();
        let sync_events = events.clone();
        let (cleared, synced) = clear_then_sync(
            true,
            || async move {
                clear_events.lock().await.push("clear");
                Ok::<_, Error>(vec!["global"])
            },
            || async move {
                sync_events.lock().await.push("sync");
                Ok::<_, Error>(7)
            },
        )
        .await
        .unwrap();
        assert_eq!(cleared, Some(vec!["global"]));
        assert_eq!(synced, 7);
        assert_eq!(*events.lock().await, ["clear", "sync"]);

        let sync_ran = Arc::new(AtomicBool::new(false));
        let sync_flag = sync_ran.clone();
        let result = clear_then_sync(
            true,
            || async { Err::<Vec<()>, _>(Error::other("clear failed")) },
            || async move {
                sync_flag.store(true, Ordering::SeqCst);
                Ok::<_, Error>(())
            },
        )
        .await;
        assert!(result.is_err());
        assert!(!sync_ran.load(Ordering::SeqCst));
    }

    #[test]
    fn error_replies() {
        let missing = Error::Conversion(ConversionError::MissingArgument { target_type: "a" });
        assert!(
            default_error_reply(&FrameworkMessages::default(), &missing, "add")
                .unwrap()
                .contains("`a`")
        );
        let cd = Error::Cooldown(crate::error::CooldownError {
            retry_after: std::time::Duration::from_secs(3),
        });
        assert!(
            default_error_reply(&FrameworkMessages::default(), &cd, "daily")
                .unwrap()
                .contains("3.0s")
        );
        let forbidden = CheckError::BotMissingPermission {
            permission: "MANAGE_MESSAGES for purge (Discord returned HTTP 403)".into(),
        }
        .into();
        assert!(
            default_error_reply(&FrameworkMessages::default(), &forbidden, "purge")
                .unwrap()
                .contains("MANAGE_MESSAGES")
        );
        let vietnamese = FrameworkMessages::vietnamese();
        assert!(default_error_reply(&vietnamese, &forbidden, "purge")
            .unwrap()
            .contains("không đủ quyền"));
    }

    #[test]
    fn did_you_mean_suggests_only_close_names() {
        let names = ["daily", "help", "ping", "prefix"];
        assert_eq!(closest_command_name("pign", &names, true), Some("ping"));
        assert_eq!(closest_command_name("PING", &names, true), None);
        assert_eq!(closest_command_name("xyzzy", &names, true), None);
        assert_eq!(closest_command_name("hepl", &names, true), Some("help"));
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn group_listing_uses_message_template() {
        let mut group = CommandGroup::new("prefix");
        group.add_command(
            Command::builder("show", Arc::new(|_| Box::pin(async { Ok(()) })))
                .description("Show prefix")
                .build(),
        );
        let text = group_command_listing(&FrameworkMessages::default(), "!", &group);
        assert!(text.starts_with("Subcommands for `!prefix`:"));
        assert!(text.contains("`!prefix show` — Show prefix"));
    }
}
