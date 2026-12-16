//! Components V2 layouts and channel-message transport.
//!
//! Serenity 0.12.5 skips V2 layout blocks when decoding `Message.components`.
//! Interactions still contain their `custom_id`, including buttons inside
//! containers. Keep the layout or the raw receipt when editing or inspecting it;
//! rebuilding it from Serenity's component list would lose those blocks.
//! Builders describe presentation only. Register interactive callbacks separately
//! using the bot's dynamic-item registry; `Button::on_click` is not installed here.

use std::collections::HashSet;

use serde_json::{json, Value};
use serenity::{
    builder::CreateAttachment,
    http::{LightMethod, Multipart, MultipartUpload, Request, Route},
};

use crate::{
    error::{ApiError, Error, Result},
    ext::commands::Context,
    http::Http,
    model::{ChannelId, Color, MessageId},
    ui::{Button, ButtonStyle},
};

/// One message-layout block, constructed from the typed builders in this module.
#[derive(Clone, Debug)]
pub struct V2Component(Value);

/// An accessory accepted by a [`Section`]: a button or thumbnail.
#[derive(Clone, Debug)]
pub struct SectionAccessory(Value);

macro_rules! component {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug)]
        pub struct $name(Value);
        impl From<$name> for V2Component {
            fn from(value: $name) -> Self {
                Self(value.0)
            }
        }
    };
}

component!(
    TextDisplay,
    "A block of Discord markdown text, counted toward the message's 4000-character total."
);
component!(
    Container,
    "A visual group of layout blocks. Containers cannot contain other containers."
);
component!(
    Section,
    "One to three text blocks paired with a required button or thumbnail accessory."
);
component!(
    MediaGallery,
    "A gallery containing one to ten images or other Discord-supported media items."
);
component!(
    FileDisplay,
    "A display for the uploaded attachment named by its filename."
);
component!(
    Separator,
    "A divider or vertical gap between layout blocks."
);
component!(
    ActionRow,
    "A row containing one to five buttons; callbacks must be registered separately."
);

impl TextDisplay {
    /// Create a text block; empty text is rejected when the layout is validated.
    pub fn new(content: impl Into<String>) -> Self {
        Self(json!({"type": 10, "content": content.into()}))
    }
}

impl From<&str> for TextDisplay {
    fn from(content: &str) -> Self {
        Self::new(content)
    }
}

impl From<String> for TextDisplay {
    fn from(content: String) -> Self {
        Self::new(content)
    }
}

impl Container {
    /// Create an empty container; add at least one child before sending.
    pub fn new() -> Self {
        Self(json!({"type": 17, "components": []}))
    }

    /// Append a supported child. Nested containers are rejected by validation.
    pub fn component(mut self, component: impl Into<V2Component>) -> Self {
        push(&mut self.0, "components", component.into().0);
        self
    }

    /// Set the RGB accent color; values above `0xFFFFFF` are rejected.
    pub fn accent_color(mut self, color: Color) -> Self {
        self.0["accent_color"] = json!(color.0);
        self
    }

    /// Blur the container until the reader chooses to reveal it.
    pub fn spoiler(mut self, spoiler: bool) -> Self {
        self.0["spoiler"] = json!(spoiler);
        self
    }
}

impl Default for Container {
    fn default() -> Self {
        Self::new()
    }
}

impl Section {
    /// Create a section with its required button or thumbnail accessory.
    pub fn new(accessory: impl Into<SectionAccessory>) -> Self {
        Self(json!({"type": 9, "components": [], "accessory": accessory.into().0}))
    }

    /// Append a text block; sections require one to three blocks.
    pub fn text(mut self, text: impl Into<TextDisplay>) -> Self {
        push(&mut self.0, "components", text.into().0);
        self
    }
}

/// A small image used as a section accessory, rather than a top-level block.
#[derive(Clone, Debug)]
pub struct Thumbnail(Value);

impl Thumbnail {
    /// Reference an HTTP(S) image URL or `attachment://filename`.
    pub fn new(url: impl Into<String>) -> Self {
        Self(json!({"type": 11, "media": {"url": url.into()}}))
    }

    /// Set alternative text, up to 1024 characters.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.0["description"] = json!(description.into());
        self
    }

    /// Blur the image until revealed.
    pub fn spoiler(mut self, spoiler: bool) -> Self {
        self.0["spoiler"] = json!(spoiler);
        self
    }
}

impl From<Thumbnail> for SectionAccessory {
    fn from(thumbnail: Thumbnail) -> Self {
        Self(thumbnail.0)
    }
}

impl From<Button> for SectionAccessory {
    fn from(button: Button) -> Self {
        Self(button_value(button))
    }
}

/// One gallery media reference with optional alternative text and spoiler state.
#[derive(Clone, Debug)]
pub struct MediaGalleryItem(Value);

impl MediaGalleryItem {
    /// Reference an HTTP(S) media URL or `attachment://filename`.
    pub fn new(url: impl Into<String>) -> Self {
        Self(json!({"media": {"url": url.into()}}))
    }

    /// Set alternative text, up to 1024 characters.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.0["description"] = json!(description.into());
        self
    }

    /// Blur the media until revealed.
    pub fn spoiler(mut self, spoiler: bool) -> Self {
        self.0["spoiler"] = json!(spoiler);
        self
    }
}

impl MediaGallery {
    /// Create an empty gallery; add one to ten items before sending.
    pub fn new() -> Self {
        Self(json!({"type": 12, "items": []}))
    }

    /// Append a media item to the gallery.
    pub fn item(mut self, item: MediaGalleryItem) -> Self {
        push(&mut self.0, "items", item.0);
        self
    }
}

impl Default for MediaGallery {
    fn default() -> Self {
        Self::new()
    }
}

impl FileDisplay {
    /// Reference the exact filename supplied to [`ComponentsV2::attachment`].
    pub fn new(filename: impl Into<String>) -> Self {
        Self(json!({"type": 13, "file": {"url": format!("attachment://{}", filename.into())}}))
    }

    /// Hide the file until revealed.
    pub fn spoiler(mut self, spoiler: bool) -> Self {
        self.0["spoiler"] = json!(spoiler);
        self
    }
}

impl Separator {
    /// Create a small gap with a visible divider.
    pub fn new() -> Self {
        Self(json!({"type": 14, "divider": true, "spacing": 1}))
    }

    /// Choose whether the dividing line is visible.
    pub fn divider(mut self, divider: bool) -> Self {
        self.0["divider"] = json!(divider);
        self
    }

    /// Select large (`true`) or small (`false`) vertical padding.
    pub fn large(mut self, large: bool) -> Self {
        self.0["spacing"] = json!(if large { 2 } else { 1 });
        self
    }
}

impl Default for Separator {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionRow {
    /// Create an empty row; add one to five buttons before sending.
    pub fn new() -> Self {
        Self(json!({"type": 1, "components": []}))
    }

    /// Append a button's presentation. Its callback and legacy row are ignored.
    pub fn button(mut self, button: Button) -> Self {
        push(&mut self.0, "components", button_value(button));
        self
    }
}

impl Default for ActionRow {
    fn default() -> Self {
        Self::new()
    }
}

/// A Components V2 message with at most 40 components and 4000 text characters.
///
/// Legacy content, embeds, stickers and polls cannot be mixed into this message.
/// Numeric component IDs are assigned by Discord. Custom IDs must be unique.
/// An optional single file is uploaded in memory; multiple-file upload is not
/// exposed because Serenity 0.12.5's public multipart attachment API cannot
/// assign distinct upload IDs. Referenced attachments must be supplied here.
#[derive(Debug, Default)]
pub struct ComponentsV2 {
    components: Vec<V2Component>,
    attachment: Option<CreateAttachment>,
}

impl ComponentsV2 {
    /// Create an empty layout; add at least one block before sending.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a top-level layout block.
    pub fn component(mut self, component: impl Into<V2Component>) -> Self {
        self.components.push(component.into());
        self
    }

    /// Set or replace the single upload, identified by its exact filename.
    /// Data is held in memory and Discord enforces its upload quota at send time.
    pub fn attachment(mut self, data: impl Into<Vec<u8>>, filename: impl Into<String>) -> Self {
        self.attachment = Some(CreateAttachment::bytes(data, filename));
        self
    }

    /// Validate layout, text, IDs and attachment references and produce JSON.
    /// Mention parsing is disabled by default; text displays never ping users.
    pub fn to_payload(&self) -> Result<Value> {
        let filename = self.attachment.as_ref().map(|file| file.filename.as_str());
        if let Some(filename) = filename {
            if filename.is_empty() || filename.contains(['/', '\\', '\r', '\n', '\0']) {
                return Err(Error::other(
                    "attachment filename must be a nonempty basename",
                ));
            }
        }
        let mut budget = Budget::default();
        if self.components.is_empty() {
            return Err(Error::other(
                "a Components V2 message requires at least one block",
            ));
        }
        for component in &self.components {
            validate_component(&component.0, false, filename, &mut budget)?;
        }
        let mut payload = json!({
            "flags": 32768,
            "components": self.components.iter().map(|block| &block.0).collect::<Vec<_>>(),
            "allowed_mentions": {"parse": []},
        });
        if let Some(file) = &self.attachment {
            payload["attachments"] = json!([{"id": 0, "filename": file.filename}]);
        }
        Ok(payload)
    }

    /// Send a public channel message using Serenity's existing HTTP rate limiter.
    /// This does not acknowledge an interaction or use an interaction webhook.
    pub async fn send(self, http: &Http, channel_id: ChannelId) -> Result<ComponentsV2Message> {
        let request = self.into_request(channel_id)?;
        let raw: Value = http.serenity().fire(request).await.map_err(ApiError)?;
        ComponentsV2Message::from_response(raw)
    }

    /// Split into the validated JSON payload and the optional upload, for
    /// interaction-response transport in `Context::respond_components_v2`.
    pub(crate) fn into_parts(self) -> Result<(Value, Vec<CreateAttachment>)> {
        let payload = self.to_payload()?;
        let files = self.attachment.into_iter().collect();
        Ok((payload, files))
    }

    fn into_request(self, channel_id: ChannelId) -> Result<Request<'static>> {
        let payload = self.to_payload()?;
        let mut request = Request::new(Route::ChannelMessages { channel_id }, LightMethod::Post);
        request = if let Some(file) = self.attachment {
            request.multipart(Some(Multipart {
                upload: MultipartUpload::Attachments(vec![file]),
                fields: vec![],
                payload_json: Some(payload.to_string()),
            }))
        } else {
            request.body(Some(payload.to_string().into_bytes()))
        };
        Ok(request)
    }
}

/// Wrap a V2 payload as an initial interaction response (type 4,
/// CHANNEL_MESSAGE_WITH_SOURCE).
pub(crate) fn interaction_response_payload(mut payload: Value, ephemeral: bool) -> Value {
    if ephemeral {
        // IS_COMPONENTS_V2 (32768) | EPHEMERAL (64).
        payload["flags"] = json!(32768 | 64);
    }
    json!({ "type": 4, "data": payload })
}

/// Shape a V2 payload for editing the original interaction response:
/// legacy content/embeds are cleared so Discord accepts the V2 flag.
pub(crate) fn interaction_edit_payload(mut payload: Value) -> Value {
    payload["content"] = Value::Null;
    payload["embeds"] = json!([]);
    payload
}

/// A sent message receipt preserving the complete response JSON and V2 layout.
#[derive(Clone, Debug)]
pub struct ComponentsV2Message {
    /// ID assigned by Discord to the created message.
    pub id: MessageId,
    /// Channel where the message was created.
    pub channel_id: ChannelId,
    /// Complete response; Serenity's typed `Message` would omit V2 blocks.
    pub raw: Value,
}

impl ComponentsV2Message {
    fn from_response(raw: Value) -> Result<Self> {
        let id = |field: &str| {
            raw[field]
                .as_str()
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|value| *value != 0)
                .ok_or_else(|| Error::other(format!("message response has invalid {field}")))
        };
        Ok(Self {
            id: MessageId::new(id("id")?),
            channel_id: ChannelId::new(id("channel_id")?),
            raw,
        })
    }
}

impl Context {
    /// Send a Components V2 layout as a new public message in this channel.
    ///
    /// Unlike [`Context::send`], this always uses the bot's channel endpoint.
    /// For a slash/button/modal context, acknowledge the interaction separately
    /// (for example with [`Context::respond`]) before sending the layout.
    pub async fn send_components_v2(&self, layout: ComponentsV2) -> Result<ComponentsV2Message> {
        if self.test_sink.is_some() {
            let (payload, _files) = layout.into_parts()?;
            self.record_test_message(
                crate::ext::commands::context::RecordedKind::ComponentsV2,
                None,
                None,
                false,
            );
            return Ok(ComponentsV2Message {
                id: MessageId::new(1),
                channel_id: self.channel_id(),
                raw: payload,
            });
        }
        layout.send(self.http(), self.channel_id()).await
    }
}

fn push(value: &mut Value, field: &str, child: Value) {
    // INFALLIBLE: every caller initializes this private array in its constructor.
    value[field]
        .as_array_mut()
        .expect("builder array exists")
        .push(child);
}

fn button_value(button: Button) -> Value {
    let style = match button.style {
        ButtonStyle::Primary => 1,
        ButtonStyle::Secondary => 2,
        ButtonStyle::Success => 3,
        ButtonStyle::Danger => 4,
        ButtonStyle::Link => 5,
    };
    let mut value = json!({"type": 2, "style": style, "disabled": button.disabled});
    if let Some(label) = button.label {
        value["label"] = json!(label);
    }
    if let Some(url) = button.url {
        value["url"] = json!(url);
        value["style"] = json!(5);
    } else if style != 5 {
        value["custom_id"] = json!(button.custom_id);
    }
    value
}

#[derive(Default)]
struct Budget {
    components: usize,
    text: usize,
    ids: HashSet<String>,
}

impl Budget {
    fn component(&mut self) -> Result<()> {
        self.components += 1;
        if self.components > 40 {
            return Err(Error::other("Components V2 allows at most 40 components"));
        }
        Ok(())
    }
}

fn validate_component(
    value: &Value,
    inside_container: bool,
    filename: Option<&str>,
    budget: &mut Budget,
) -> Result<()> {
    budget.component()?;
    match value["type"].as_u64() {
        Some(1) => {
            let buttons = children(value, "components");
            if !(1..=5).contains(&buttons.len()) {
                return Err(Error::other("an action row requires one to five buttons"));
            }
            for button in buttons {
                budget.component()?;
                validate_button(button, budget)?;
            }
        }
        Some(9) => {
            let texts = children(value, "components");
            if !(1..=3).contains(&texts.len()) {
                return Err(Error::other("a section requires one to three text blocks"));
            }
            for text in texts {
                validate_component(text, inside_container, filename, budget)?;
            }
            let accessory = &value["accessory"];
            budget.component()?;
            match accessory["type"].as_u64() {
                Some(2) => validate_button(accessory, budget)?,
                Some(11) => validate_media(accessory, "media", filename)?,
                _ => return Err(Error::other("invalid section accessory")),
            }
        }
        Some(10) => {
            let text = value["content"].as_str().unwrap_or_default();
            if text.is_empty() {
                return Err(Error::other("a text display must not be empty"));
            }
            budget.text += text.chars().count();
            if budget.text > 4000 {
                return Err(Error::other(
                    "text displays total more than 4000 characters",
                ));
            }
        }
        Some(12) => {
            let items = children(value, "items");
            if !(1..=10).contains(&items.len()) {
                return Err(Error::other("a media gallery requires one to ten items"));
            }
            for item in items {
                validate_media(item, "media", filename)?;
            }
        }
        Some(13) => {
            let url = value["file"]["url"].as_str().unwrap_or_default();
            if !url.starts_with("attachment://") {
                return Err(Error::other("file displays require attachment references"));
            }
            validate_url(url, filename)?;
        }
        Some(14) => {}
        Some(17) if !inside_container => {
            let blocks = children(value, "components");
            if blocks.is_empty() {
                return Err(Error::other("a container requires at least one child"));
            }
            if value["accent_color"]
                .as_u64()
                .is_some_and(|v| v > 0xFF_FFFF)
            {
                return Err(Error::other("container accent color must fit 24 bits"));
            }
            for block in blocks {
                validate_component(block, true, filename, budget)?;
            }
        }
        _ => {
            return Err(Error::other(
                "component is not allowed in this layout position",
            ))
        }
    }
    Ok(())
}

fn children<'a>(value: &'a Value, field: &str) -> &'a [Value] {
    value[field]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn validate_media(value: &Value, field: &str, filename: Option<&str>) -> Result<()> {
    validate_url(value[field]["url"].as_str().unwrap_or_default(), filename)?;
    if value["description"]
        .as_str()
        .is_some_and(|text| text.chars().count() > 1024)
    {
        return Err(Error::other("media description exceeds 1024 characters"));
    }
    Ok(())
}

fn validate_url(text: &str, filename: Option<&str>) -> Result<()> {
    if let Some(reference) = text.strip_prefix("attachment://") {
        if Some(reference) == filename {
            return Ok(());
        }
        return Err(Error::other(
            "attachment reference must match the uploaded filename",
        ));
    }
    let valid = url::Url::parse(text)
        .ok()
        .is_some_and(|url| matches!(url.scheme(), "https" | "http") && url.host_str().is_some());
    if !valid {
        return Err(Error::other("media and link URLs must use HTTP(S)"));
    }
    Ok(())
}

fn validate_button(button: &Value, budget: &mut Budget) -> Result<()> {
    let label = button["label"].as_str().unwrap_or_default();
    if label.is_empty() || label.chars().count() > 80 {
        return Err(Error::other(
            "a button label must contain one to 80 characters",
        ));
    }
    if button["style"] == 5 {
        let url = button["url"].as_str().unwrap_or_default();
        if url.chars().count() > 512 || url.starts_with("attachment://") {
            return Err(Error::other("invalid link button URL"));
        }
        validate_url(url, None)?;
    } else {
        let id = button["custom_id"].as_str().unwrap_or_default();
        if id.is_empty() || id.chars().count() > 100 {
            return Err(Error::other(
                "button custom_id must contain one to 100 characters",
            ));
        }
        if !budget.ids.insert(id.to_owned()) {
            return Err(Error::other(
                "component custom IDs must be unique in the message",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_display_blocks_and_attachment_have_valid_payload_fields() {
        let payload = ComponentsV2::new()
            .component(
                Container::new()
                    .accent_color(Color::GREEN)
                    .spoiler(true)
                    .component(TextDisplay::new("title"))
                    .component(
                        Section::new(
                            Thumbnail::new("https://example.com/a.png")
                                .description("alt")
                                .spoiler(true),
                        )
                        .text("body"),
                    )
                    .component(
                        MediaGallery::new().item(
                            MediaGalleryItem::new("attachment://a.txt")
                                .description("file")
                                .spoiler(true),
                        ),
                    )
                    .component(Separator::new().divider(false).large(true))
                    .component(ActionRow::new().button(Button::new("read:1").label("Read"))),
            )
            .component(FileDisplay::new("a.txt").spoiler(true))
            .attachment(b"fixture".to_vec(), "a.txt")
            .to_payload()
            .unwrap();
        assert_eq!(payload["flags"], 32768);
        assert_eq!(payload["allowed_mentions"], json!({"parse": []}));
        assert!(payload.get("content").is_none());
        assert!(payload.get("embeds").is_none());
        let blocks = &payload["components"][0]["components"];
        assert_eq!(blocks[0]["type"], 10);
        assert_eq!(blocks[1]["accessory"]["type"], 11);
        assert_eq!(blocks[2]["items"][0]["media"]["url"], "attachment://a.txt");
        assert_eq!(blocks[3]["spacing"], 2);
        assert_eq!(blocks[4]["components"][0]["custom_id"], "read:1");
        assert_eq!(
            payload["components"][1]["file"]["url"],
            "attachment://a.txt"
        );
        assert_eq!(payload["attachments"][0]["id"], 0);
    }

    #[test]
    fn validates_nested_component_and_aggregate_text_budgets() {
        let mut layout = ComponentsV2::new();
        for _ in 0..40 {
            layout = layout.component(Separator::new());
        }
        assert!(layout.to_payload().is_ok());
        assert!(layout.component(Separator::new()).to_payload().is_err());
        let mut container = Container::new();
        for _ in 0..39 {
            container = container.component(Separator::new());
        }
        assert!(ComponentsV2::new()
            .component(container.clone())
            .to_payload()
            .is_ok());
        assert!(ComponentsV2::new()
            .component(container.component(Separator::new()))
            .to_payload()
            .is_err());
        assert!(ComponentsV2::new()
            .component(TextDisplay::new("界".repeat(2000)))
            .component(TextDisplay::new("x".repeat(2000)))
            .to_payload()
            .is_ok());
        assert!(ComponentsV2::new()
            .component(TextDisplay::new("x".repeat(3000)))
            .component(Section::new(Button::new("ok").label("OK")).text("x".repeat(1001)))
            .to_payload()
            .is_err());
    }

    #[test]
    fn rejects_invalid_layout_positions_and_collection_sizes() {
        assert!(ComponentsV2::new().to_payload().is_err());
        assert!(ComponentsV2::new()
            .component(Container::new())
            .to_payload()
            .is_err());
        assert!(ComponentsV2::new()
            .component(
                Container::new().component(Container::new().component(TextDisplay::new("nested")))
            )
            .to_payload()
            .is_err());
        assert!(ComponentsV2::new()
            .component(Section::new(Button::new("a").label("A")))
            .to_payload()
            .is_err());
        let section = Section::new(Button::new("a").label("A"))
            .text("a")
            .text("b")
            .text("c")
            .text("d");
        assert!(ComponentsV2::new().component(section).to_payload().is_err());
        assert!(ComponentsV2::new()
            .component(MediaGallery::new())
            .to_payload()
            .is_err());
        let mut gallery = MediaGallery::new();
        for _ in 0..11 {
            gallery = gallery.item(MediaGalleryItem::new("https://example.com/a"));
        }
        assert!(ComponentsV2::new().component(gallery).to_payload().is_err());
        let mut row = ActionRow::new();
        for id in 0..6 {
            row = row.button(Button::new(id.to_string()).label("A"));
        }
        assert!(ComponentsV2::new().component(row).to_payload().is_err());
    }

    #[test]
    fn validates_buttons_urls_ids_descriptions_and_file_references() {
        assert!(ComponentsV2::new()
            .component(
                ActionRow::new()
                    .button(Button::new("same").label("A"))
                    .button(Button::new("same").label("B"))
            )
            .to_payload()
            .is_err());
        for id in [String::new(), "a".repeat(101)] {
            assert!(ComponentsV2::new()
                .component(ActionRow::new().button(Button::new(id).label("A")))
                .to_payload()
                .is_err());
        }
        for label in [String::new(), "a".repeat(81)] {
            assert!(ComponentsV2::new()
                .component(ActionRow::new().button(Button::new("a").label(label)))
                .to_payload()
                .is_err());
        }
        assert!(ComponentsV2::new()
            .component(
                ActionRow::new().button(
                    Button::new("ignored")
                        .label("Link")
                        .url("https://example.com")
                )
            )
            .to_payload()
            .is_ok());
        for url in ["", "javascript:bad", "attachment://missing"] {
            assert!(ComponentsV2::new()
                .component(MediaGallery::new().item(MediaGalleryItem::new(url)))
                .to_payload()
                .is_err());
        }
        assert!(ComponentsV2::new()
            .component(
                Section::new(Thumbnail::new("https://example.com").description("x".repeat(1025)))
                    .text("body")
            )
            .to_payload()
            .is_err());
        assert!(ComponentsV2::new()
            .component(FileDisplay::new("missing"))
            .to_payload()
            .is_err());
        assert!(ComponentsV2::new()
            .component(FileDisplay::new("a"))
            .attachment(vec![], "b")
            .to_payload()
            .is_err());
        assert!(ComponentsV2::new()
            .component(TextDisplay::new("a"))
            .attachment(vec![], "../a")
            .to_payload()
            .is_err());
    }

    #[test]
    fn receipt_preserves_nested_layout_and_rejects_missing_ids() {
        let raw = json!({"id": "123", "channel_id": "456", "components": [
            {"type": 17, "components": [{"type": 10, "content": "hello"}]}]});
        let receipt = ComponentsV2Message::from_response(raw.clone()).unwrap();
        assert_eq!(receipt.id.get(), 123);
        assert_eq!(receipt.channel_id.get(), 456);
        assert_eq!(receipt.raw, raw);
        for raw in [
            json!({}),
            json!({"id":"0","channel_id":"1"}),
            json!({"id":"1","channel_id":"bad"}),
        ] {
            assert!(ComponentsV2Message::from_response(raw).is_err());
        }
    }

    #[test]
    fn channel_transport_builds_json_or_real_multipart_without_network() {
        let channel = ChannelId::new(456);
        let json_request = ComponentsV2::new()
            .component(TextDisplay::new("plain"))
            .into_request(channel)
            .unwrap();
        let payload: Value = serde_json::from_slice(json_request.body_ref().unwrap()).unwrap();
        assert_eq!(payload["flags"], 32768);
        assert_eq!(json_request.method_ref(), &LightMethod::Post);
        assert!(
            matches!(json_request.route_ref(), Route::ChannelMessages { channel_id } if *channel_id == channel)
        );

        let request = ComponentsV2::new()
            .component(FileDisplay::new("a.txt"))
            .attachment(b"payload".to_vec(), "a.txt")
            .into_request(channel)
            .unwrap();
        assert!(request.body_ref().is_none());
        let built = request
            .build(&Default::default(), "", None)
            .unwrap()
            .build()
            .unwrap();
        assert!(built.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data; boundary="));
        assert_eq!(built.url().path(), "/api/v10/channels/456/messages");
        assert!(built.body().is_some());
    }

    #[test]
    fn serenity_decodes_nested_v2_button_custom_id_while_omitting_layout() {
        use serenity::model::application::{ComponentInteraction, ComponentInteractionDataKind};

        let payload =
            ComponentsV2::new()
                .component(Container::new().component(
                    Section::new(Button::new("counter:7").label("Count")).text("Counter"),
                ))
                .to_payload()
                .unwrap();
        let mut message = serde_json::to_value(crate::model::Message::default()).unwrap();
        message["id"] = json!("123");
        message["channel_id"] = json!("456");
        message["flags"] = json!(32768);
        message["components"] = payload["components"].clone();
        let interaction = json!({
            "id": "1", "application_id": "2", "channel_id": "456",
            "data": {"custom_id": "counter:7", "component_type": 2},
            "user": crate::model::User::default(), "token": "", "version": 1,
            "message": message, "locale": "en-US", "entitlements": [],
            "attachment_size_limit": 10_000_000,
        });
        let interaction: ComponentInteraction = serde_json::from_value(interaction).unwrap();
        assert_eq!(interaction.data.custom_id, "counter:7");
        assert!(matches!(
            interaction.data.kind,
            ComponentInteractionDataKind::Button
        ));
        assert_eq!(interaction.message.id.get(), 123);
        assert!(interaction.message.components.is_empty());
    }
}
