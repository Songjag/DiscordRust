//! Command-system specific errors.
//!
//! These are re-exported from the top-level [`crate::error`] module but also
//! available here for consumers that only `use crate::ext::commands::*`.

pub use crate::error::{
    CheckError, CommandError, ConversionError, CooldownError, RegistrationError,
};

/// The result type used by command functions.
pub type CommandResult<T = ()> = crate::error::Result<T>;
