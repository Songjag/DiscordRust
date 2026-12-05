//! Prefix command representation.
//!
//! A [`Command`] is the metadata and callback for a single bot command.
//! Analogous to `discord.ext.commands.Command`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::ext::commands::checks::BoxedCheck;
use crate::ext::commands::context::Context;
use crate::ext::commands::cooldown::Cooldown;

/// The function signature every command callback must match.
///
/// `Box::pin` lives here (internal) — it is banned from user code per DESIGN.md.
pub type CommandCallback = Arc<dyn Fn(Context) -> PreparedCommand + Send + Sync>;

/// A lazy invocation that owns the context and already-converted arguments.
#[doc(hidden)]
pub type PreparedCommand = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

#[doc(hidden)]
pub type PrepareCommand = Arc<
    dyn Fn(Context) -> Pin<Box<dyn Future<Output = Result<PreparedCommand>> + Send>> + Send + Sync,
>;

/// Type for per-command error handlers.
pub type CommandErrorHandler =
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

/// Auto-wrap trait: converts `Result<T, Error>` to `Result<(), Error>`.
///
/// Used by the `#[command]` macro so users can write `ctx.send("...").await`
/// as the last expression without `.map(|_| ())` or `Ok(())`.
pub trait AutoResult {
    /// Discard a successful callback value while preserving any error.
    fn auto_result(self) -> Result<()>;
}

impl<T> AutoResult for Result<T, Error> {
    fn auto_result(self) -> Result<()> {
        self.map(|_| ())
    }
}

/// Metadata and callback for a prefix command.
#[derive(Clone)]
pub struct Command {
    /// Primary name used to invoke the command.
    pub name: String,
    /// Alternative invocation names registered alongside the primary name.
    pub aliases: Vec<String>,
    /// Description displayed by the default help command.
    pub description: Option<String>,
    /// Optional argument-usage text for help output.
    pub usage: Option<String>,
    /// Whether the command is omitted from default help output.
    pub hidden: bool,
    /// Whether the dispatcher permits invoking the command.
    pub enabled: bool,
    /// Predicates that must succeed before the callback runs.
    pub checks: Vec<BoxedCheck>,
    /// Optional rate limit consumed before the callback runs.
    pub cooldown: Option<Arc<Cooldown>>,
    /// Concurrent-invocation limit, from
    /// `#[command(max_concurrency = ...)]`.
    pub max_concurrency: Option<super::concurrency::MaxConcurrency>,
    pub(crate) concurrency_limiter: super::concurrency::ConcurrencyLimiter,
    pub(crate) prepare: PrepareCommand,
    /// Optional per-command error handler.
    /// If None, errors propagate to cog/global handlers.
    pub error_handler: Option<CommandErrorHandler>,
    /// Optional cog-level check (runs before command checks).
    pub cog_check: Option<CogCheck>,
    /// Optional cog-level before_invoke hook.
    pub cog_before_invoke: Option<CogBeforeInvoke>,
    /// Optional cog-level after_invoke hook.
    pub cog_after_invoke: Option<CogAfterInvoke>,
    /// Optional cog-level error handler.
    pub cog_error: Option<CogErrorHandler>,
}

impl Command {
    /// Start building a command with its invocation name and callback.
    pub fn builder(name: impl Into<String>, callback: CommandCallback) -> CommandBuilder {
        CommandBuilder::new(name, callback)
    }

    /// Build a command with a distinct argument-conversion phase (used by macros).
    #[doc(hidden)]
    pub fn prepared_builder(name: impl Into<String>, prepare: PrepareCommand) -> CommandBuilder {
        CommandBuilder::prepared(name, prepare)
    }

    /// Iterate over the primary name followed by all aliases.
    pub fn all_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }

    /// Acquire this command's concurrency permit, if it has a
    /// `max_concurrency` spec. Shared by [`Command::invoke`] and the
    /// bot dispatcher so both paths enforce the limit identically.
    pub(crate) async fn acquire_permit(
        &self,
        ctx: &Context,
    ) -> Result<Option<super::concurrency::ConcurrencyPermit>> {
        match &self.max_concurrency {
            Some(spec) => Ok(Some(
                self.concurrency_limiter
                    .acquire(spec, ctx.author().id, ctx.guild_id(), ctx.channel_id())
                    .await?,
            )),
            None => Ok(None),
        }
    }

    /// Run checks, acquire a concurrency permit, convert arguments, consume cooldown, and call the handler.
    pub async fn invoke(&self, ctx: Context) -> Result<()> {
        for check in &self.checks {
            check.run(&ctx).await?;
        }
        // discord.py order: checks → permit → argument parsing →
        // cooldown → callback, so a fail-fast rejection never
        // consumes a cooldown use.
        let _permit = self.acquire_permit(&ctx).await?;
        let prepared = (self.prepare)(ctx.clone()).await?;
        self.consume_cooldown(&ctx).await?;
        prepared.await
    }

    pub(crate) async fn consume_cooldown(&self, ctx: &Context) -> Result<()> {
        if let Some(cd) = &self.cooldown {
            cd.check(ctx.author().id, ctx.channel_id(), ctx.guild_id())
                .await?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Command")
            .field("name", &self.name)
            .field("aliases", &self.aliases)
            .field("description", &self.description)
            .field("hidden", &self.hidden)
            .field("enabled", &self.enabled)
            .finish()
    }
}

// ── Builder ───────────────────────────────────────────────────────────────────

/// Fluent builder for a prefix command's metadata and callback.
pub struct CommandBuilder {
    name: String,
    aliases: Vec<String>,
    description: Option<String>,
    usage: Option<String>,
    hidden: bool,
    enabled: bool,
    checks: Vec<BoxedCheck>,
    cooldown: Option<Arc<Cooldown>>,
    max_concurrency: Option<super::concurrency::MaxConcurrency>,
    prepare: PrepareCommand,
    error_handler: Option<CommandErrorHandler>,
    cog_check: Option<CogCheck>,
    cog_before_invoke: Option<CogBeforeInvoke>,
    cog_after_invoke: Option<CogAfterInvoke>,
    cog_error: Option<CogErrorHandler>,
}

impl CommandBuilder {
    /// Create a command builder from its name and asynchronous callback.
    pub fn new(name: impl Into<String>, callback: CommandCallback) -> Self {
        Self::prepared(
            name,
            Arc::new(move |ctx| {
                let callback = callback.clone();
                Box::pin(async move {
                    let invocation: PreparedCommand = Box::pin(async move { callback(ctx).await });
                    Ok(invocation)
                })
            }),
        )
    }

    fn prepared(name: impl Into<String>, prepare: PrepareCommand) -> Self {
        Self {
            name: name.into(),
            aliases: Vec::new(),
            description: None,
            usage: None,
            hidden: false,
            enabled: true,
            checks: Vec::new(),
            cooldown: None,
            max_concurrency: None,
            prepare,
            error_handler: None,
            cog_check: None,
            cog_before_invoke: None,
            cog_after_invoke: None,
            cog_error: None,
        }
    }

    /// Append one alternative invocation name.
    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.aliases.push(alias.into());
        self
    }

    /// Append several alternative invocation names.
    pub fn aliases(mut self, aliases: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.aliases.extend(aliases.into_iter().map(Into::into));
        self
    }

    /// Set the description displayed in help output.
    pub fn description(mut self, desc: impl Into<String>) -> Self {
        self.description = Some(desc.into());
        self
    }

    /// Set the argument-usage text displayed in help output.
    pub fn usage(mut self, usage: impl Into<String>) -> Self {
        self.usage = Some(usage.into());
        self
    }

    /// Choose whether to omit the command from default help output.
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Append a predicate that must succeed before invocation.
    pub fn check(mut self, check: BoxedCheck) -> Self {
        self.checks.push(check);
        self
    }

    /// Set the rate limit consumed before the callback runs.
    pub fn cooldown(mut self, cooldown: Cooldown) -> Self {
        self.cooldown = Some(Arc::new(cooldown));
        self
    }

    /// Limit how many invocations of this command may run at once.
    pub fn max_concurrency(mut self, spec: super::concurrency::MaxConcurrency) -> Self {
        self.max_concurrency = Some(spec);
        self
    }

    /// Set a per-command error handler.
    ///
    /// This handler runs before the cog's `cog_error` and the global `on_error`.
    /// If it returns `Ok(())`, the error is considered handled.
    pub fn error_handler(mut self, handler: CommandErrorHandler) -> Self {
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

    /// Finish building the command without registering it on a bot.
    pub fn build(self) -> Command {
        Command {
            name: self.name,
            aliases: self.aliases,
            description: self.description,
            usage: self.usage,
            hidden: self.hidden,
            enabled: self.enabled,
            checks: self.checks,
            cooldown: self.cooldown,
            max_concurrency: self.max_concurrency,
            concurrency_limiter: super::concurrency::ConcurrencyLimiter::default(),
            prepare: self.prepare,
            error_handler: self.error_handler,
            cog_check: self.cog_check,
            cog_before_invoke: self.cog_before_invoke,
            cog_after_invoke: self.cog_after_invoke,
            cog_error: self.cog_error,
        }
    }
}
