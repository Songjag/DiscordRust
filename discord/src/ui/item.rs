//! The [`Item`] trait — the common interface for all UI components.

use async_trait::async_trait;

use crate::error::Result;
use crate::interaction::ComponentInteractionData;

/// A component that can be placed inside a [`super::view::View`].
///
/// Analogous to `discord.ui.Item`.
#[async_trait]
pub trait Item: Send + Sync + 'static {
    /// The `custom_id` that identifies this item in interaction payloads.
    fn custom_id(&self) -> &str;

    /// The row this item should appear on (0–4). `None` lets Discord decide.
    fn row(&self) -> Option<u8> {
        None
    }

    /// Whether this item is currently disabled.
    fn disabled(&self) -> bool {
        false
    }

    /// Called when the user interacts with this item.
    async fn on_interact(&self, interaction: ComponentInteractionData) -> Result<()>;
}
