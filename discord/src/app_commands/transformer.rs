//! Slash command argument transformation.
//!
//! The [`Transformer`] trait converts a raw Discord interaction option value
//! into a typed Rust value, analogous to `discord.app_commands.Transformer`.

use std::future::Future;
use std::pin::Pin;

use serenity::model::application::CommandDataOptionValue;

use crate::error::{ConversionError, Error, Result};

/// Convert a Discord interaction option value into a typed Rust value.
pub trait Transformer: Sized + Send {
    /// The Discord option type this transformer accepts.
    fn transform(
        value: &CommandDataOptionValue,
    ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send + '_>>;
}

// ── Built-in implementations ──────────────────────────────────────────────────

impl Transformer for String {
    fn transform(
        value: &CommandDataOptionValue,
    ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send + '_>> {
        let result = match value {
            CommandDataOptionValue::String(s) => Ok(s.clone()),
            _ => Err(Error::Conversion(ConversionError::ParseFailed {
                input: format!("{value:?}"),
                target_type: "String",
                reason: "expected a string option".into(),
            })),
        };
        Box::pin(async move { result })
    }
}

impl Transformer for i64 {
    fn transform(
        value: &CommandDataOptionValue,
    ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send + '_>> {
        let result = match value {
            CommandDataOptionValue::Integer(n) => Ok(*n),
            _ => Err(Error::Conversion(ConversionError::ParseFailed {
                input: format!("{value:?}"),
                target_type: "i64",
                reason: "expected an integer option".into(),
            })),
        };
        Box::pin(async move { result })
    }
}

impl Transformer for f64 {
    fn transform(
        value: &CommandDataOptionValue,
    ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send + '_>> {
        let result = match value {
            CommandDataOptionValue::Number(n) => Ok(*n),
            _ => Err(Error::Conversion(ConversionError::ParseFailed {
                input: format!("{value:?}"),
                target_type: "f64",
                reason: "expected a number option".into(),
            })),
        };
        Box::pin(async move { result })
    }
}

impl Transformer for bool {
    fn transform(
        value: &CommandDataOptionValue,
    ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send + '_>> {
        let result = match value {
            CommandDataOptionValue::Boolean(b) => Ok(*b),
            _ => Err(Error::Conversion(ConversionError::ParseFailed {
                input: format!("{value:?}"),
                target_type: "bool",
                reason: "expected a boolean option".into(),
            })),
        };
        Box::pin(async move { result })
    }
}

use crate::model::UserId;

impl Transformer for UserId {
    fn transform(
        value: &CommandDataOptionValue,
    ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send + '_>> {
        let result = match value {
            CommandDataOptionValue::User(u) => Ok(*u),
            _ => Err(Error::Conversion(ConversionError::EntityNotFound {
                entity_type: "UserId",
                input: format!("{value:?}"),
            })),
        };
        Box::pin(async move { result })
    }
}
