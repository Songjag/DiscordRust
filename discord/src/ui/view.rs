//! The [`View`] — a container for interactive UI components.
//!
//! Analogous to `discord.ui.View`.
//!
//! A `View` holds a collection of [`Item`]s (buttons, select menus) and routes
//! incoming component interactions to the right handler based on `custom_id`.
//!
//! # Example
//!
//! ```rust
//! use discord::ui::{Button, ButtonStyle, View};
//! let mut view = View::new();
//! view.add_item(
//!     Button::new("yes").label("Yes").style(ButtonStyle::Success)
//!         .on_click(|i| async move { i.respond("You said yes!").await }),
//! );
//! view.add_item(
//!     Button::new("no").label("No").style(ButtonStyle::Danger)
//!         .on_click(|i| async move { i.respond("You said no!").await }),
//! );
//! assert!(view.get_item("yes").is_some());
//! assert!(view.get_item("no").is_some());
//! ```

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::error::Result;
use crate::interaction::ComponentInteractionData;
use crate::ui::item::Item;

/// A container for interactive message components.
///
/// Analogous to `discord.ui.View`.
///
/// ```
/// use discord::ui::{Button, View};
///
/// let mut view = View::new();
/// view.add_item(Button::new("confirm").label("Confirm"));
/// assert!(view.get_item("confirm").is_some());
/// ```
pub struct View {
    /// Items keyed by `custom_id`.
    items: HashMap<String, Arc<dyn Item>>,
    /// How long the view listens for interactions. `None` = no timeout.
    pub timeout: Option<Duration>,
}

impl View {
    /// Create an empty view.
    pub fn new() -> Self {
        Self {
            items: HashMap::new(),
            timeout: Some(Duration::from_secs(180)),
        }
    }

    /// Create a view with no timeout.
    pub fn persistent() -> Self {
        Self {
            items: HashMap::new(),
            timeout: None,
        }
    }

    /// Set the interaction timeout.
    pub fn timeout(mut self, duration: Duration) -> Self {
        self.timeout = Some(duration);
        self
    }

    /// Add an item to this view.
    pub fn add_item(&mut self, item: impl Item) {
        self.items
            .insert(item.custom_id().to_owned(), Arc::new(item));
    }

    /// Look up an item by its `custom_id`.
    pub fn get_item(&self, custom_id: &str) -> Option<&Arc<dyn Item>> {
        self.items.get(custom_id)
    }

    /// Dispatch a component interaction to the matching item.
    ///
    /// Returns `Ok(true)` if a handler was found and called, `Ok(false)` if
    /// no item with the given `custom_id` exists.
    pub async fn dispatch(&self, interaction: ComponentInteractionData) -> Result<bool> {
        let custom_id = interaction.custom_id().to_owned();
        if let Some(item) = self.items.get(&custom_id) {
            item.on_interact(interaction).await?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Iterate over all items.
    pub fn items(&self) -> impl Iterator<Item = &Arc<dyn Item>> {
        self.items.values()
    }
}

impl Default for View {
    fn default() -> Self {
        Self::new()
    }
}
