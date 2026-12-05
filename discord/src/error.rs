//! Structured error hierarchy for the discord framework.
//!
//! Errors are organized by origin:
//! - [`enum@Error`] is the top-level framework error.
//! - [`CommandError`] covers command execution failures.
//! - [`CheckError`] covers failed permission/predicate checks.
//! - [`CooldownError`] exposes retry timing.
//! - [`ConversionError`] covers argument parsing.
//! - [`RegistrationError`] covers command tree / cog setup.
//! - [`ApiError`] wraps lower-level Serenity/HTTP errors.

use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

/// Top-level framework error.
#[derive(Debug, Error, Clone)]
pub enum Error {
    /// A gateway event wait timed out.
    #[error("timed out waiting for a gateway event")]
    WaitTimeout,

    /// A Discord API / HTTP error from Serenity.
    #[error("api error: {0}")]
    Api(Arc<ApiError>),

    /// A command failed during execution.
    #[error("command error: {0}")]
    Command(#[from] CommandError),

    /// A check rejected the invocation.
    #[error("check failed: {0}")]
    Check(#[from] CheckError),

    /// A cooldown is active.
    #[error("on cooldown: retry after {0:?}")]
    Cooldown(#[from] CooldownError),

    /// A `max_concurrency` limit is already reached.
    #[error("max concurrency reached: {0}")]
    MaxConcurrency(#[from] MaxConcurrencyError),

    /// Argument conversion failed.
    #[error("conversion error: {0}")]
    Conversion(#[from] ConversionError),

    /// Command/cog registration failed.
    #[error("registration error: {0}")]
    Registration(#[from] RegistrationError),

    /// An I/O or environment error (token loading, etc.).
    #[error("io error: {0}")]
    Io(Arc<std::io::Error>),

    /// Catch-all for unexpected errors.
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// Convenience constructor for ad-hoc errors.
    pub fn other(msg: impl Into<String>) -> Self {
        Error::Other(msg.into())
    }
}

impl From<ApiError> for Error {
    fn from(e: ApiError) -> Self {
        Error::Api(Arc::new(e))
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(Arc::new(e))
    }
}

/// Errors produced during command execution.
#[derive(Debug, Error, Clone)]
pub enum CommandError {
    /// The command name was not found in the registry.
    #[error("unknown command: {name}")]
    NotFound {
        /// The command name that was not found.
        name: String,
    },

    /// The command requires a guild context but was invoked in DMs.
    #[error("command '{name}' can only be used in a guild")]
    GuildOnly {
        /// The command name that requires a guild context.
        name: String,
    },

    /// The command requires a DM context but was invoked in a guild.
    #[error("command '{name}' can only be used in DMs")]
    DmOnly {
        /// The command name that requires a DM context.
        name: String,
    },

    /// The command was invoked with the wrong number of arguments.
    #[error("command '{name}' expected {expected} argument(s), got {got}")]
    BadArgCount {
        /// The command name with the wrong argument count.
        name: String,
        /// The expected number of arguments.
        expected: usize,
        /// The actual number of arguments received.
        got: usize,
    },

    /// A user-supplied error from inside command logic.
    #[error("command '{name}' failed: {source}")]
    Execution {
        /// The command name that failed.
        name: String,
        /// The underlying error from user code.
        #[source]
        source: Arc<dyn std::error::Error + Send + Sync>,
    },
}

impl CommandError {
    /// Wrap any error as a command execution failure.
    pub fn execution(
        name: impl Into<String>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        CommandError::Execution {
            name: name.into(),
            source: Arc::new(source),
        }
    }
}

/// A predicate / permission check failed.
#[derive(Debug, Error, Clone)]
pub enum CheckError {
    /// The invoking user is not the bot owner.
    #[error("this command is owner-only")]
    OwnerOnly,

    /// The invoking user lacks a required Discord permission.
    #[error("missing permission: {permission}")]
    MissingPermission {
        /// The permission that is missing.
        permission: String,
    },

    /// A custom check returned false.
    #[error("check failed: {reason}")]
    Custom {
        /// The reason for the check failure.
        reason: String,
    },

    /// The bot itself lacks a required permission.
    #[error("bot missing permission: {permission}")]
    BotMissingPermission {
        /// The permission that the bot lacks.
        permission: String,
    },
}

/// A rate-limit / cooldown is active on this command.
#[derive(Debug, Error, Clone)]
#[error("command is on cooldown, retry after {retry_after:?}")]
pub struct CooldownError {
    /// How long the caller should wait before retrying.
    pub retry_after: Duration,
}

/// A command's `max_concurrency` limit is already reached.
#[derive(Debug, Error, Clone)]
#[error("too many concurrent invocations: {number} already running per {per}")]
pub struct MaxConcurrencyError {
    /// The configured limit that was reached.
    pub number: u32,
    /// The scope the limit applies to ("user", "guild", "channel" or "global").
    pub per: &'static str,
}

/// Argument parsing / type conversion failed.
#[derive(Debug, Error, Clone)]
pub enum ConversionError {
    /// Could not parse the value into the expected type.
    #[error("cannot convert '{input}' to {target_type}: {reason}")]
    ParseFailed {
        /// The input string that failed to parse.
        input: String,
        /// The target type that was expected.
        target_type: &'static str,
        /// The reason why parsing failed.
        reason: String,
    },

    /// The input was missing entirely when a value was required.
    #[error("missing required argument for {target_type}")]
    MissingArgument {
        /// The target type that was expected.
        target_type: &'static str,
    },

    /// A Discord entity (user, channel, role…) could not be resolved.
    #[error("could not resolve {entity_type} from '{input}'")]
    EntityNotFound {
        /// The type of entity that could not be resolved.
        entity_type: &'static str,
        /// The input string that failed to resolve to an entity.
        input: String,
    },
}

/// Errors that occur while registering commands, cogs, or extensions.
#[derive(Debug, Error, Clone)]
pub enum RegistrationError {
    /// A command with this name already exists in the registry.
    #[error("duplicate command name: '{name}'")]
    DuplicateCommand {
        /// The command name that already exists.
        name: String,
    },

    /// A cog with this name is already loaded.
    #[error("cog already loaded: '{name}'")]
    DuplicateCog {
        /// The cog name that is already loaded.
        name: String,
    },

    /// Attempt to unload a cog that is not loaded.
    #[error("cog not found: '{name}'")]
    CogNotFound {
        /// The cog name that was not found.
        name: String,
    },

    /// The command tree sync with Discord failed.
    #[error("failed to sync command tree: {reason}")]
    SyncFailed {
        /// The reason why the sync failed.
        reason: String,
    },
}

/// A wrapper around Serenity's error type so callers don't need to import Serenity directly.
#[derive(Debug, Error)]
#[error("serenity error: {0}")]
pub struct ApiError(#[from] pub serenity::Error);

/// Convenience alias used throughout the framework.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    #[test]
    fn framework_error_stays_small() {
        // Keep callback Results below Clippy's large-error threshold.
        assert!(std::mem::size_of::<super::Error>() <= 128);
    }
}
