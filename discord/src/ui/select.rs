//! Select menu component.
//!
//! Analogous to `discord.ui.Select`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;

use crate::error::Result;
use crate::interaction::ComponentInteractionData;
use crate::ui::item::Item;

/// A single option in a select menu.
#[derive(Debug, Clone)]
pub struct SelectOption {
    /// The human-readable label.
    pub label: String,
    /// The value sent to the interaction handler.
    pub value: String,
    /// Optional description shown below the label.
    pub description: Option<String>,
    /// Whether this option is selected by default.
    pub default: bool,
}

impl SelectOption {
    /// Create an unselected option from its visible label and submitted value.
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            description: None,
            default: false,
        }
    }

    /// Set the description displayed beneath this option's label.
    pub fn description(mut self, desc: impl Into<String>) -> Self {
        self.description = Some(desc.into());
        self
    }

    /// Choose whether the option is initially selected.
    pub fn default(mut self, is_default: bool) -> Self {
        self.default = is_default;
        self
    }
}

/// The callback type for select menu handlers.
pub type SelectCallback = Arc<
    dyn Fn(
            ComponentInteractionData,
            Vec<String>,
        ) -> Pin<Box<dyn Future<Output = Result<()>> + Send>>
        + Send
        + Sync,
>;

/// A dropdown select menu.
///
/// Analogous to `discord.ui.Select`.
pub struct Select {
    /// Unique identifier.
    pub custom_id: String,
    /// Placeholder text shown when nothing is selected.
    pub placeholder: Option<String>,
    /// Minimum number of selections required.
    pub min_values: u8,
    /// Maximum number of selections allowed.
    pub max_values: u8,
    /// The available options.
    pub options: Vec<SelectOption>,
    /// The row this select appears on.
    pub row: Option<u8>,
    /// Whether this select is disabled.
    pub disabled: bool,
    callback: Option<SelectCallback>,
}

impl Select {
    /// Create an empty select menu requiring exactly one choice by default.
    pub fn new(custom_id: impl Into<String>) -> Self {
        Self {
            custom_id: custom_id.into(),
            placeholder: None,
            min_values: 1,
            max_values: 1,
            options: Vec::new(),
            row: None,
            disabled: false,
            callback: None,
        }
    }

    /// Set the text displayed before the user selects an option.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    /// Set the minimum number of choices a user must select.
    pub fn min_values(mut self, min: u8) -> Self {
        self.min_values = min;
        self
    }

    /// Set the maximum number of choices a user may select.
    pub fn max_values(mut self, max: u8) -> Self {
        self.max_values = max;
        self
    }

    /// Append one choice to the menu.
    pub fn option(mut self, option: SelectOption) -> Self {
        self.options.push(option);
        self
    }

    /// Append several choices to the menu.
    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// Set the action row containing this menu, numbered 0 through 4.
    pub fn row(mut self, row: u8) -> Self {
        self.row = Some(row);
        self
    }

    /// Choose whether the menu is disabled.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Set the selection handler.
    pub fn on_select<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(ComponentInteractionData, Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.callback = Some(Arc::new(move |i, v| Box::pin(f(i, v))));
        self
    }
}

#[async_trait]
impl Item for Select {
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
            // Extract selected values from the interaction data.
            use serenity::model::application::ComponentInteractionDataKind;
            let values = match &interaction.inner.data.kind {
                ComponentInteractionDataKind::StringSelect { values } => values.clone(),
                _ => vec![],
            };
            (cb)(interaction, values).await
        } else {
            Ok(())
        }
    }
}
