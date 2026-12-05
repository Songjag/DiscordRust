//! Application command errors.

use thiserror::Error;

/// Errors specific to application command registration and execution.
#[derive(Debug, Error)]
pub enum AppCommandError {
    /// A command with this name already exists in the tree.
    #[error("duplicate application command: '{name}'")]
    DuplicateCommand {
        /// Name that conflicts with an existing registration.
        name: String,
    },

    /// A command was not found in the tree.
    #[error("application command not found: '{name}'")]
    NotFound {
        /// Name that could not be found in the registry.
        name: String,
    },

    /// The Discord API rejected the command tree sync.
    #[error("command tree sync failed: {reason}")]
    SyncFailed {
        /// Explanation of the command-sync failure.
        reason: String,
    },

    /// An autocomplete handler returned too many choices.
    #[error("autocomplete returned {count} choices (max 25)")]
    TooManyChoices {
        /// Number of choices returned by the provider.
        count: usize,
    },
}

/// Convenience alias.
pub type AppCommandResult<T = ()> = crate::error::Result<T>;
