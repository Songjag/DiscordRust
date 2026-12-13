//! Modal (dialog) component.
//!
//! Analogous to `discord.ui.Modal`.
//!
//! # Example
//!
//! ```rust
//! use discord::prelude::{async_trait, Result};
//! use discord::ui::{Modal, TextInput};
//! use discord::interaction::ModalInteractionData;
//! struct FeedbackModal;
//!
//! #[async_trait]
//! impl Modal for FeedbackModal {
//!     fn custom_id(&self) -> &str { "feedback_modal" }
//!     fn title(&self) -> &str { "Feedback" }
//!     fn inputs(&self) -> Vec<TextInput> {
//!         vec![TextInput::new("feedback", "Your feedback")]
//!     }
//!     async fn on_submit(&self, interaction: ModalInteractionData) -> Result<()> {
//!         interaction.respond("Thanks for your feedback!").await
//!     }
//! }
//! assert_eq!(FeedbackModal.title(), "Feedback");
//! assert_eq!(FeedbackModal.inputs().len(), 1);
//! ```

use async_trait::async_trait;

use serenity::builder::{CreateActionRow, CreateInputText, CreateModal};
use serenity::model::application::InputTextStyle as SerenityInputTextStyle;

use crate::error::Result;
use crate::interaction::ModalInteractionData;

/// A text input field inside a modal.
#[derive(Debug, Clone)]
pub struct TextInput {
    /// The `custom_id` for this input (used to retrieve the value on submit).
    pub custom_id: String,
    /// The label shown above the input.
    pub label: String,
    /// Short (single-line) or Paragraph (multi-line).
    pub style: TextInputStyle,
    /// Placeholder text shown inside the empty input.
    pub placeholder: Option<String>,
    /// Pre-filled value.
    pub value: Option<String>,
    /// Whether the field is required.
    pub required: bool,
    /// Minimum input length.
    pub min_length: Option<u16>,
    /// Maximum input length.
    pub max_length: Option<u16>,
}

/// The style of a text input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextInputStyle {
    /// A single-line input.
    #[default]
    Short,
    /// A multi-line paragraph input.
    Paragraph,
}

impl From<TextInputStyle> for SerenityInputTextStyle {
    fn from(s: TextInputStyle) -> Self {
        match s {
            TextInputStyle::Short => SerenityInputTextStyle::Short,
            TextInputStyle::Paragraph => SerenityInputTextStyle::Paragraph,
        }
    }
}

impl TextInput {
    /// Create a required, single-line input with its custom ID and label.
    pub fn new(custom_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            custom_id: custom_id.into(),
            label: label.into(),
            style: TextInputStyle::Short,
            placeholder: None,
            value: None,
            required: true,
            min_length: None,
            max_length: None,
        }
    }

    /// Choose a single-line or paragraph input style.
    pub fn style(mut self, style: TextInputStyle) -> Self {
        self.style = style;
        self
    }

    /// Set placeholder text shown while the input is empty.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    /// Set the input's initial text value.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Choose whether the user must fill in this input.
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }
}

/// Implement this trait to define a modal form.
///
/// Analogous to `discord.ui.Modal`.
#[async_trait]
pub trait Modal: Send + Sync + 'static {
    /// Unique identifier for this modal.
    fn custom_id(&self) -> &str;

    /// Title shown at the top of the modal dialog.
    fn title(&self) -> &str;

    /// The text input fields in this modal.
    fn inputs(&self) -> Vec<TextInput> {
        vec![]
    }

    /// Called when the user submits the modal.
    async fn on_submit(&self, interaction: ModalInteractionData) -> Result<()>;

    /// Build the Serenity `CreateModal` payload.
    fn build(&self) -> CreateModal {
        let inputs: Vec<CreateActionRow> = self
            .inputs()
            .into_iter()
            .map(|inp| {
                let mut ci = CreateInputText::new(inp.style.into(), &inp.label, &inp.custom_id)
                    .required(inp.required);
                if let Some(ph) = &inp.placeholder {
                    ci = ci.placeholder(ph);
                }
                if let Some(v) = &inp.value {
                    ci = ci.value(v);
                }
                if let Some(min) = inp.min_length {
                    ci = ci.min_length(min);
                }
                if let Some(max) = inp.max_length {
                    ci = ci.max_length(max);
                }
                CreateActionRow::InputText(ci)
            })
            .collect();

        CreateModal::new(self.custom_id(), self.title()).components(inputs)
    }
}
