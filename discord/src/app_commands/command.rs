//! Slash command representation.
//!
//! [`SlashCommand`] is the metadata and callback for a single application
//! command. Analogous to `discord.app_commands.Command`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::app_commands::checks::BoxedAppCheck;
use crate::app_commands::params::SlashParameter;
use crate::error::{Error, Result};
use crate::ext::commands::context::Context;
use crate::ext::commands::cooldown::Cooldown;
use crate::model::GuildId;

/// The function signature every slash command callback must match.
pub type SlashCallback =
    Arc<dyn Fn(Context) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

/// Type for per-slash-command error handlers.
pub type SlashErrorHandler =
    Arc<dyn Fn(Context, Error) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

/// Type for cog-level check (runs before command checks).
pub type CogCheck =
    Arc<dyn Fn(Context) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

/// Type for cog-level before_invoke hook.
pub type CogBeforeInvoke =
    Arc<dyn Fn(Context) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

/// Type for cog-level after_invoke hook.
pub type CogAfterInvoke = Arc<
    dyn Fn(Context, Result<()>) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync,
>;

/// Type for cog-level error handler.
pub type CogErrorHandler =
    Arc<dyn Fn(Context, Error) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;

/// Metadata and callback for a slash command.
///
/// Analogous to `discord.app_commands.Command`.
#[derive(Clone)]
pub struct SlashCommand {
    pub(crate) availability: super::CommandAvailability,
    pub(crate) cog_owner: Option<std::sync::Arc<str>>,
    /// Command name as registered with Discord.
    pub name: String,
    /// Human-readable description (required by Discord).
    pub description: String,
    /// Localized names by locale, from
    /// `#[slash(name_localizations = "...")]`.
    pub name_localizations: Vec<(String, String)>,
    /// Localized descriptions by locale, from
    /// `#[slash(description_localizations = "...")]`.
    pub description_localizations: Vec<(String, String)>,
    /// Typed arguments in signature order; registration puts required options first.
    pub options: Vec<SlashParameter>,
    /// If set, the command is only registered to this guild.
    pub guild_id: Option<GuildId>,
    /// Default member permissions required to use this command.
    pub default_member_permissions: Option<crate::model::Permissions>,
    /// Whether the command is enabled in DMs.
    pub dm_permission: bool,
    /// Checks run before the callback.
    pub checks: Vec<BoxedAppCheck>,
    /// Optional rate limit applied after checks and before the callback.
    pub cooldown: Option<Arc<Cooldown>>,
    /// Concurrent-invocation limit, from
    /// `#[slash(max_concurrency = ...)]`.
    pub max_concurrency: Option<crate::ext::commands::MaxConcurrency>,
    pub(crate) concurrency_limiter: crate::ext::commands::concurrency::ConcurrencyLimiter,
    /// The command logic.
    pub(crate) callback: SlashCallback,
    /// Optional per-command error handler.
    /// If None, errors propagate to cog/global handlers.
    pub error_handler: Option<SlashErrorHandler>,
    /// Optional cog-level check (runs before command checks).
    pub cog_check: Option<CogCheck>,
    /// Optional cog-level before_invoke hook.
    pub cog_before_invoke: Option<CogBeforeInvoke>,
    /// Optional cog-level after_invoke hook.
    pub cog_after_invoke: Option<CogAfterInvoke>,
    /// Optional cog-level error handler.
    pub cog_error: Option<CogErrorHandler>,
}

impl SlashCommand {
    /// Start building a new slash command.
    pub fn builder(
        name: impl Into<String>,
        description: impl Into<String>,
        callback: SlashCallback,
    ) -> SlashCommandBuilder {
        SlashCommandBuilder::new(name, description, callback)
    }

    pub(crate) fn validate_options(&self, ctx: &Context) -> Result<()> {
        if let Some(interaction) = ctx.command_interaction() {
            for option in &interaction.data.options {
                if !self.options.iter().any(|param| param.name == option.name) {
                    return Err(Error::other(format!(
                        "unknown slash option '{}'",
                        option.name
                    )));
                }
            }
        }
        for option in &self.options {
            option.validate(ctx)?;
        }
        Ok(())
    }

    /// Shared definition used by both command-tree and bot sync paths.
    pub(crate) fn create_command(&self) -> serenity::builder::CreateCommand {
        let mut command = serenity::builder::CreateCommand::new(&self.name)
            .description(&self.description)
            .set_options(self.create_options());
        for (locale, name) in &self.name_localizations {
            command = command.name_localized(locale, name);
        }
        for (locale, description) in &self.description_localizations {
            command = command.description_localized(locale, description);
        }
        if let Some(permissions) = self.default_member_permissions {
            command = command.default_member_permissions(permissions);
        }
        self.availability.apply(command)
    }

    pub(crate) fn create_options(&self) -> Vec<serenity::builder::CreateCommandOption> {
        let mut options: Vec<_> = self.options.iter().collect();
        options.sort_by_key(|option| !option.required);
        options
            .into_iter()
            .map(SlashParameter::create_option)
            .collect()
    }

    /// Acquire this command's concurrency permit, if it has a
    /// `max_concurrency` spec. Shared by [`SlashCommand::invoke`] and
    /// the bot dispatcher. When the bucket is full and the spec queues
    /// (`wait = true`), the interaction is deferred first: the wait
    /// may exceed Discord's 3-second response window, and an
    /// undeferred wait would surface as "the application did not
    /// respond".
    pub(crate) async fn acquire_permit(
        &self,
        ctx: &Context,
    ) -> Result<Option<crate::ext::commands::concurrency::ConcurrencyPermit>> {
        let Some(spec) = &self.max_concurrency else {
            return Ok(None);
        };
        let (author, guild, channel) = (ctx.author().id, ctx.guild_id(), ctx.channel_id());
        match self
            .concurrency_limiter
            .try_acquire(spec, author, guild, channel)
        {
            Ok(permit) => Ok(Some(permit)),
            Err(error) => {
                if !spec.wait {
                    return Err(error);
                }
                // Best-effort: a failed defer must not lose the slot.
                let _ = ctx.defer().await;
                let permit = self
                    .concurrency_limiter
                    .acquire(spec, author, guild, channel)
                    .await?;
                Ok(Some(permit))
            }
        }
    }

    /// Invoke the command, running checks first.
    pub async fn invoke(&self, ctx: Context) -> Result<()> {
        for check in &self.checks {
            check.run(&ctx).await?;
        }
        self.validate_options(&ctx)?;
        // discord.py order: checks → permit → cooldown → callback, so
        // a fail-fast rejection never consumes a cooldown use.
        let _permit = self.acquire_permit(&ctx).await?;
        if let Some(cooldown) = &self.cooldown {
            cooldown
                .check(ctx.author().id, ctx.channel_id(), ctx.guild_id())
                .await?;
        }
        (self.callback)(ctx).await
    }
}

impl std::fmt::Debug for SlashCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlashCommand")
            .field("name", &self.name)
            .field("description", &self.description)
            .field("guild_id", &self.guild_id)
            .finish()
    }
}

// ── Builder ───────────────────────────────────────────────────────────────────

/// Fluent builder for [`SlashCommand`].
pub struct SlashCommandBuilder {
    name: String,
    description: String,
    name_localizations: Vec<(String, String)>,
    description_localizations: Vec<(String, String)>,
    options: Vec<SlashParameter>,
    guild_id: Option<GuildId>,
    default_member_permissions: Option<crate::model::Permissions>,
    dm_permission: bool,
    availability: super::CommandAvailability,
    checks: Vec<BoxedAppCheck>,
    cooldown: Option<Arc<Cooldown>>,
    max_concurrency: Option<crate::ext::commands::MaxConcurrency>,
    callback: SlashCallback,
    error_handler: Option<SlashErrorHandler>,
    cog_check: Option<CogCheck>,
    cog_before_invoke: Option<CogBeforeInvoke>,
    cog_after_invoke: Option<CogAfterInvoke>,
    cog_error: Option<CogErrorHandler>,
}

impl SlashCommandBuilder {
    /// Create a slash-command builder with its name, description, and asynchronous callback.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        callback: SlashCallback,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            name_localizations: Vec::new(),
            description_localizations: Vec::new(),
            options: Vec::new(),
            guild_id: None,
            default_member_permissions: None,
            dm_permission: true,
            availability: super::CommandAvailability::default(),
            checks: Vec::new(),
            cooldown: None,
            max_concurrency: None,
            callback,
            error_handler: None,
            cog_check: None,
            cog_before_invoke: None,
            cog_after_invoke: None,
            cog_error: None,
        }
    }

    /// Add a localized command name for one locale (e.g. `"vi"`).
    pub fn name_localized(mut self, locale: impl Into<String>, name: impl Into<String>) -> Self {
        self.name_localizations.push((locale.into(), name.into()));
        self
    }

    /// Add a localized command description for one locale (e.g. `"vi"`).
    pub fn description_localized(
        mut self,
        locale: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.description_localizations
            .push((locale.into(), description.into()));
        self
    }

    /// Set all localizations at once (normally generated by
    /// `#[slash(name_localizations = "...", description_localizations = "...")]`).
    pub fn localizations(
        mut self,
        name: Vec<(String, String)>,
        description: Vec<(String, String)>,
    ) -> Self {
        self.name_localizations = name;
        self.description_localizations = description;
        self
    }

    /// Add typed argument metadata (normally generated by `#[slash]`).
    pub fn option(mut self, parameter: SlashParameter) -> Self {
        self.options.push(parameter);
        self
    }

    /// Restrict registration to this guild instead of the global scope.
    pub fn guild_id(mut self, id: GuildId) -> Self {
        self.guild_id = Some(id);
        self
    }

    /// Set the default member permissions advertised in the command definition.
    pub fn default_member_permissions(mut self, perms: crate::model::Permissions) -> Self {
        self.default_member_permissions = Some(perms);
        self
    }

    /// Record whether the command is available in direct messages.
    pub fn dm_permission(mut self, allowed: bool) -> Self {
        self.dm_permission = allowed;
        self
    }

    /// Append an application-command check to run before the callback.
    pub fn check(mut self, check: BoxedAppCheck) -> Self {
        self.checks.push(check);
        self
    }

    /// Apply a per-user/channel/guild/global cooldown after checks pass.
    pub fn cooldown(mut self, cooldown: Cooldown) -> Self {
        self.cooldown = Some(Arc::new(cooldown));
        self
    }

    /// Limit how many invocations of this command may run at once.
    pub fn max_concurrency(mut self, spec: crate::ext::commands::MaxConcurrency) -> Self {
        self.max_concurrency = Some(spec);
        self
    }

    /// Set a per-command error handler.
    ///
    /// This handler runs before the cog's `cog_error` and the global `on_error`.
    /// If it returns `Ok(())`, the error is considered handled.
    pub fn error_handler(mut self, handler: SlashErrorHandler) -> Self {
        self.error_handler = Some(handler);
        self
    }

    /// Set a cog-level check (runs before command checks).
    pub fn cog_check(mut self, check: CogCheck) -> Self {
        self.cog_check = Some(check);
        self
    }

    /// Set a cog-level before_invoke hook.
    pub fn cog_before_invoke(mut self, hook: CogBeforeInvoke) -> Self {
        self.cog_before_invoke = Some(hook);
        self
    }

    /// Set a cog-level after_invoke hook.
    pub fn cog_after_invoke(mut self, hook: CogAfterInvoke) -> Self {
        self.cog_after_invoke = Some(hook);
        self
    }

    /// Set a cog-level error handler.
    pub fn cog_error(mut self, handler: CogErrorHandler) -> Self {
        self.cog_error = Some(handler);
        self
    }

    /// Set global-command interaction surfaces (guild, bot DM or private channel).
    pub fn contexts(mut self, contexts: Vec<super::InteractionContext>) -> Self {
        self.availability.contexts = Some(contexts);
        self
    }

    /// Set guild/user installation types; the application must enable them too.
    pub fn installation_types(mut self, types: Vec<super::InstallationContext>) -> Self {
        self.availability.installations = Some(types);
        self
    }

    /// Finish building the slash command without registering or syncing it.
    pub fn build(self) -> SlashCommand {
        SlashCommand {
            cog_owner: None,
            availability: self.availability,
            name: self.name,
            description: self.description,
            name_localizations: self.name_localizations,
            description_localizations: self.description_localizations,
            options: self.options,
            guild_id: self.guild_id,
            default_member_permissions: self.default_member_permissions,
            dm_permission: self.dm_permission,
            checks: self.checks,
            cooldown: self.cooldown,
            max_concurrency: self.max_concurrency,
            concurrency_limiter: crate::ext::commands::concurrency::ConcurrencyLimiter::default(),
            callback: self.callback,
            error_handler: self.error_handler,
            cog_check: self.cog_check,
            cog_before_invoke: self.cog_before_invoke,
            cog_after_invoke: self.cog_after_invoke,
            cog_error: self.cog_error,
        }
    }
}
