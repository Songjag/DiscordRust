//! Application command errors.

use thiserror::Error;

/// Errors specific to application command registration and execution.
#[derive(Debug, Error)]
pub enum AppCommandError {
    /// A command with this name already exists in the tree.
    #[error("duplicate application command: '{name}'")]
    DuplicateCommand { name: String },

    /// A command was not found in the tree.
    #[error("application command not found: '{name}'")]
    NotFound { name: String },

    /// The Discord API rejected the command tree sync.
    #[error("command tree sync failed: {reason}")]
    SyncFailed { reason: String },

    /// An autocomplete handler returned too many choices.
    #[error("autocomplete returned {count} choices (max 25)")]
    TooManyChoices { count: usize },
}

/// Convenience alias.
pub type AppCommandResult<T = ()> = crate::error::Result<T>;
