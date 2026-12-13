//! Button component.
//!
//! Analogous to `discord.ui.Button`.
//!
//! # Example
//!
//! ```rust
//! use discord::ui::{Button, ButtonStyle};
//! let btn = Button::new("confirm")
//!     .label("Confirm")
//!     .style(ButtonStyle::Success)
//!     .on_click(|interaction| async move {
//!         interaction.respond("Confirmed!").await
//!     });
//! assert_eq!(btn.custom_id, "confirm");
//! ```

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;

use crate::error::Result;
use crate::interaction::ComponentInteractionData;
use crate::ui::item::Item;

/// The visual style of a button, matching Discord's API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonStyle {
    /// Blurple (Primary).
    #[default]
    Primary,
    /// Grey (Secondary).
    Secondary,
    /// Green (Success).
    Success,
    /// Red (Danger).
    Danger,
    /// Opens a URL (no interaction).
    Link,
}

impl From<ButtonStyle> for serenity::model::application::ButtonStyle {
    fn from(s: ButtonStyle) -> Self {
        match s {
            ButtonStyle::Primary => serenity::model::application::ButtonStyle::Primary,
            ButtonStyle::Secondary => serenity::model::application::ButtonStyle::Secondary,
            ButtonStyle::Success => serenity::model::application::ButtonStyle::Success,
            ButtonStyle::Danger => serenity::model::application::ButtonStyle::Danger,
            // Link buttons use a URL rather than a custom_id; Serenity handles
            // them via a different builder variant so we fall back to Primary
            // when converting (callers should use Button::url() for link buttons).
            ButtonStyle::Link => serenity::model::application::ButtonStyle::Primary,
        }
    }
}

/// The callback type for button click handlers.
pub type ButtonCallback = Arc<
    dyn Fn(ComponentInteractionData) -> Pin<Box<dyn Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;

/// A clickable button UI component.
///
/// Analogous to `discord.ui.Button`.
pub struct Button {
    /// Unique identifier for this button.
    pub custom_id: String,
    /// The text shown on the button.
    pub label: Option<String>,
    /// The button style.
    pub style: ButtonStyle,
    /// The row this button appears on (0–4).
    pub row: Option<u8>,
    /// Whether the button is greyed out.
    pub disabled: bool,
    /// Optional URL (only meaningful with [`ButtonStyle::Link`]).
    pub url: Option<String>,
    /// Callback invoked on click.
    callback: Option<ButtonCallback>,
}

impl Button {
    /// Create a new button with the given `custom_id`.
    pub fn new(custom_id: impl Into<String>) -> Self {
        Self {
            custom_id: custom_id.into(),
            label: None,
            style: ButtonStyle::Primary,
            row: None,
            disabled: false,
            url: None,
            callback: None,
        }
    }

    /// Set the text displayed on the button.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Set the visual style; use `url` to make a link button.
    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    /// Set the action row containing this button, numbered 0 through 4.
    pub fn row(mut self, row: u8) -> Self {
        self.row = Some(row);
        self
    }

    /// Choose whether the button is disabled.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Set the destination URL used when building a link button.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Set the click handler.
    pub fn on_click<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(ComponentInteractionData) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.callback = Some(Arc::new(move |i| Box::pin(f(i))));
        self
    }
}

#[async_trait]
impl Item for Button {
    fn custom_id(&self) -> &str {
        &self.custom_id
    }

    fn row(&self) -> Option<u8> {
        self.row
    }

    fn disabled(&self) -> bool {
        self.disabled
    }

    async fn on_interact(&self, interaction: ComponentInteractionData) -> Result<()> {
        if let Some(cb) = &self.callback {
            (cb)(interaction).await
        } else {
            Ok(())
        }
    }
}
