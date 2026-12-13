//! Token-authenticated Discord webhook messages, independent of a bot/gateway.
use std::sync::Arc;

use serenity::{
    builder::{
        Builder, CreateAttachment, CreateWebhook, EditWebhook, EditWebhookMessage, ExecuteWebhook,
    },
    http::Http,
    model::id::{MessageId, WebhookId},
};

use crate::{
    error::{CheckError, Error, Result},
    ext::commands::context::{Context, IntoSend, SendValue},
    model::{ChannelId, GuildId, Message},
};

/// A locally validated webhook credential. Constructors do not access the network.
///
/// Clones share an unauthenticated HTTP client. Discord checks credentials only
/// when a message operation runs. Keep the URL/token secret; Debug is redacted.
#[derive(Clone)]
pub struct Webhook {
    http: Arc<Http>,
    id: WebhookId,
    token: String,
    username: Option<String>,
    avatar_url: Option<String>,
    thread_id: Option<ChannelId>,
}

impl std::fmt::Debug for Webhook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Webhook")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

// Never retain an upstream error: HTTP errors can contain the credential URL.
fn request_error(_: serenity::Error) -> Error {
    Error::other("webhook request failed (remote details redacted)")
}

fn management_error(error: serenity::Error) -> Error {
    if matches!(&error, serenity::Error::Http(http) if http.status_code().is_some_and(|s| s.as_u16() == 403))
    {
        CheckError::BotMissingPermission {
            permission: "MANAGE_WEBHOOKS (Discord returned HTTP 403)".into(),
        }
        .into()
    } else {
        request_error(error)
    }
}

fn validate_webhook_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.chars().count() > 80 {
        return Err(Error::other(
            "webhook name must contain 1–80 characters and not be blank",
        ));
    }
    Ok(())
}

/// Safe webhook metadata returned by bot-authenticated management operations.
///
/// Execution credentials, when Discord provides them, remain inside a redacted
/// [`Webhook`] handle. Channel-follower and other tokenless webhooks still have
/// usable metadata; [`Self::sender`] is `None` for them.
#[derive(Clone)]
pub struct WebhookInfo {
    /// The webhook ID, safe to retain for management operations.
    pub id: WebhookId,
    /// Guild containing the webhook, when supplied by Discord.
    pub guild_id: Option<GuildId>,
    /// Channel containing the webhook, when supplied by Discord.
    pub channel_id: Option<ChannelId>,
    /// Webhook's configured display name, when supplied by Discord.
    pub name: Option<String>,
    sender: Option<Webhook>,
}

impl std::fmt::Debug for WebhookInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookInfo")
            .field("id", &self.id)
            .field("guild_id", &self.guild_id)
            .field("channel_id", &self.channel_id)
            .finish_non_exhaustive()
    }
}

impl WebhookInfo {
    fn from_remote(remote: serenity::model::webhook::Webhook) -> Result<Self> {
        let sender = remote.url().ok().map(Webhook::from_url).transpose()?;
        Ok(Self {
            id: remote.id,
            guild_id: remote.guild_id,
            channel_id: remote.channel_id,
            name: remote.name,
            sender,
        })
    }

    /// A locally validated execution handle, or `None` when Discord omitted a token.
    pub fn sender(&self) -> Option<&Webhook> {
        self.sender.as_ref()
    }
}

/// Fields to change through [`Context::edit_webhook`].
///
/// Omitted fields are left unchanged. Moving a webhook requires permission in
/// both channels; Discord enforces ownership and supported channel types.
#[derive(Clone, Default)]
pub struct WebhookEdit {
    name: Option<String>,
    channel_id: Option<ChannelId>,
}

impl std::fmt::Debug for WebhookEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookEdit")
            .field("has_name", &self.name.is_some())
            .field("channel_id", &self.channel_id)
            .finish()
    }
}

impl WebhookEdit {
    /// Start an edit with no fields selected.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a nonblank name of 1–80 characters, validated before the request.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Move the webhook to another channel supported by Discord.
    pub fn channel_id(mut self, channel_id: ChannelId) -> Self {
        self.channel_id = Some(channel_id);
        self
    }

    fn build(self) -> Result<EditWebhook<'static>> {
        if self.name.is_none() && self.channel_id.is_none() {
            return Err(Error::other("webhook edit requires a name or channel"));
        }
        let mut builder = EditWebhook::new();
        if let Some(name) = self.name {
            validate_webhook_name(&name)?;
            builder = builder.name(name);
        }
        if let Some(channel) = self.channel_id {
            builder = builder.channel_id(channel);
        }
        Ok(builder)
    }
}

impl Context {
    /// Create a webhook in a guild channel using the bot's credentials.
    /// Requires MANAGE_WEBHOOKS. Authorize the invoker separately.
    pub async fn create_webhook(&self, channel: ChannelId, name: &str) -> Result<WebhookInfo> {
        validate_webhook_name(name)?;
        let remote = self
            .http
            .create_webhook(channel, &CreateWebhook::new(name), None)
            .await
            .map_err(management_error)?;
        WebhookInfo::from_remote(remote)
    }

    /// Fetch webhook metadata by ID using bot authentication (MANAGE_WEBHOOKS).
    /// A missing execution token is retained as `WebhookInfo::sender() == None`.
    pub async fn fetch_webhook(&self, id: WebhookId) -> Result<WebhookInfo> {
        WebhookInfo::from_remote(self.http.get_webhook(id).await.map_err(management_error)?)
    }

    /// Edit a webhook's name/channel using the bot's MANAGE_WEBHOOKS permission.
    /// Authorize the invoker separately. Returned credentials stay redacted.
    pub async fn edit_webhook(&self, id: WebhookId, edit: WebhookEdit) -> Result<WebhookInfo> {
        let builder = edit.build()?;
        WebhookInfo::from_remote(
            self.http
                .edit_webhook(id, &builder, None)
                .await
                .map_err(management_error)?,
        )
    }

    /// Delete a webhook using bot authentication, rather than deleting a message.
    /// Requires MANAGE_WEBHOOKS; authorize the invoker separately.
    pub async fn delete_webhook(&self, id: WebhookId) -> Result<()> {
        self.http
            .delete_webhook(id, None)
            .await
            .map_err(management_error)
    }
}

impl Webhook {
    /// Parse an HTTPS Discord URL locally. Accepts unversioned or v10 endpoints
    /// on discord.com, discordapp.com, canary.discord.com, or ptb.discord.com.
    /// Ports, userinfo, query strings, fragments and extra path segments fail.
    pub fn from_url(url: impl AsRef<str>) -> Result<Self> {
        let invalid = || Error::other("invalid HTTPS Discord webhook URL");
        let rest = url.as_ref().strip_prefix("https://").ok_or_else(invalid)?;
        let (host, path) = rest.split_once('/').ok_or_else(invalid)?;
        if !matches!(
            host,
            "discord.com" | "discordapp.com" | "canary.discord.com" | "ptb.discord.com"
        ) {
            return Err(invalid());
        }
        let path = path
            .strip_prefix("api/webhooks/")
            .or_else(|| path.strip_prefix("api/v10/webhooks/"))
            .ok_or_else(invalid)?;
        let (id, token) = path.split_once('/').ok_or_else(invalid)?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        Self::from_id_token(id.parse::<u64>().map_err(|_| invalid())?, token)
    }

    /// Build a handle without fetching webhook metadata or requiring a bot token.
    /// Accepts positive IDs and nonempty ASCII alphanumeric/underscore/hyphen tokens.
    pub fn from_id_token(id: u64, token: impl Into<String>) -> Result<Self> {
        let token = token.into();
        if id == 0
            || token.is_empty()
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(Error::other("invalid webhook id or token"));
        }
        Ok(Self {
            http: Arc::new(Http::new("")),
            id: WebhookId::new(id),
            token,
            username: None,
            avatar_url: None,
            thread_id: None,
        })
    }

    /// Set the default display name for future sends (not edits).
    pub fn username(mut self, value: impl Into<String>) -> Self {
        self.username = Some(value.into());
        self
    }

    /// Set the default avatar URL for future sends (not edits).
    pub fn avatar_url(mut self, value: impl Into<String>) -> Self {
        self.avatar_url = Some(value.into());
        self
    }

    /// Direct sends, edits and message deletes into a thread of this webhook's channel.
    /// Discord checks thread access and whether it belongs to the webhook parent.
    pub fn in_thread(mut self, thread_id: ChannelId) -> Self {
        self.thread_id = Some(thread_id);
        self
    }

    /// The thread query parameter selected on this handle, or `None` for its parent.
    pub fn thread_id(&self) -> Option<ChannelId> {
        self.thread_id
    }

    /// The public, non-secret ID of this webhook.
    pub fn id(&self) -> WebhookId {
        self.id
    }

    fn execute_builder(&self, value: impl IntoSend) -> ExecuteWebhook {
        let mut builder = match value.into_send_value() {
            SendValue::Text(text) => ExecuteWebhook::new().content(text),
            SendValue::Embed(embed) => ExecuteWebhook::new().embed(embed.to_serenity()),
        };
        if let Some(value) = &self.username {
            builder = builder.username(value);
        }
        if let Some(value) = &self.avatar_url {
            builder = builder.avatar_url(value);
        }
        if let Some(thread) = self.thread_id {
            builder = builder.in_thread(thread);
        }
        builder
    }

    fn upload_builder(&self, value: impl IntoSend, files: Vec<CreateAttachment>) -> ExecuteWebhook {
        self.execute_builder(value).files(files)
    }

    fn edit_builder(value: impl IntoSend) -> EditWebhookMessage {
        match value.into_send_value() {
            SendValue::Text(text) => EditWebhookMessage::new().content(text).embeds(vec![]),
            SendValue::Embed(embed) => EditWebhookMessage::new()
                .content("")
                .embeds(vec![embed.to_serenity()]),
        }
    }

    /// Send text or an embed and wait for the created message.
    pub async fn send(&self, value: impl IntoSend) -> Result<Message> {
        self.http
            .execute_webhook(
                self.id,
                self.thread_id,
                &self.token,
                true,
                vec![],
                &self.execute_builder(value),
            )
            .await
            .map_err(request_error)?
            .ok_or_else(|| Error::other("webhook returned no message"))
    }

    /// Send text/an embed with local file attachments, using each path's basename.
    ///
    /// The pinned Serenity transport builds multipart requests and buffers files
    /// in memory. Paths should be trusted; I/O and remote errors are redacted.
    /// The selected thread applies to this request just as for [`Self::send`].
    pub async fn send_with_files(
        &self,
        value: impl IntoSend,
        paths: impl IntoIterator<Item = impl AsRef<std::path::Path>>,
    ) -> Result<Message> {
        let mut files = Vec::new();
        for path in paths {
            files.push(
                CreateAttachment::path(path)
                    .await
                    .map_err(|_| Error::other("cannot read webhook attachment"))?,
            );
        }
        self.upload_builder(value, files)
            .execute(self.http.as_ref(), (self.id, &self.token, true))
            .await
            .map_err(request_error)?
            .ok_or_else(|| Error::other("webhook returned no message"))
    }

    /// Replace a webhook message's text/embed; clears the previous content type.
    pub async fn edit(&self, message_id: MessageId, value: impl IntoSend) -> Result<Message> {
        self.http
            .edit_webhook_message(
                self.id,
                self.thread_id,
                &self.token,
                message_id,
                &Self::edit_builder(value),
                vec![],
            )
            .await
            .map_err(request_error)
    }

    /// Delete a message sent by this webhook (not the webhook itself).
    pub async fn delete(&self, message_id: MessageId) -> Result<()> {
        self.http
            .delete_webhook_message(self.id, self.thread_id, &self.token, message_id)
            .await
            .map_err(request_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Embed;

    #[test]
    fn thread_upload_prepares_file_metadata_without_serializing_query_or_credentials() {
        let hook = Webhook::from_id_token(123, "SECRET")
            .unwrap()
            .in_thread(ChannelId::new(456));
        assert_eq!(hook.thread_id(), Some(ChannelId::new(456)));
        assert_eq!(hook.id(), WebhookId::new(123));
        let request = hook.upload_builder(
            "Attached",
            vec![
                CreateAttachment::bytes(b"first".to_vec(), "first.txt"),
                CreateAttachment::bytes(b"second".to_vec(), "second.txt"),
            ],
        );
        let payload = serenity::json::to_value(request).unwrap();
        assert_eq!(payload["content"], "Attached");
        assert_eq!(payload["attachments"][0]["filename"], "first.txt");
        assert_eq!(payload["attachments"][1]["filename"], "second.txt");
        assert_eq!(payload["attachments"].as_array().unwrap().len(), 2);
        // Final attachment indices are assigned by Serenity during take_files,
        // just before execution. At this stage IDs are still placeholders.
        // Serenity carries thread_id separately as a query parameter and moves
        // the attached bytes into multipart files when Builder::execute runs.
        assert!(payload.get("thread_id").is_none());
        assert!(!payload.to_string().contains("SECRET"));
    }

    #[test]
    fn managed_metadata_keeps_tokens_private_and_allows_tokenless_webhooks() {
        let remote = serenity::json::from_value(serenity::json::json!({
            "id":"123", "type":1, "guild_id":"1", "channel_id":"2", "name":"SECRET", "token":"SECRET"
        })).unwrap();
        let info = WebhookInfo::from_remote(remote).unwrap();
        assert_eq!(info.sender().unwrap().id(), info.id);
        assert!(!format!("{info:?} {:?}", info.sender()).contains("SECRET"));
        let remote =
            serenity::json::from_value(serenity::json::json!({"id":"124", "type":2})).unwrap();
        let info = WebhookInfo::from_remote(remote).unwrap();
        assert!(info.sender().is_none());
        assert_eq!(info.id, WebhookId::new(124));
    }

    #[test]
    fn management_edits_validate_names_and_omit_unspecified_fields() {
        assert!(WebhookEdit::new().build().is_err());
        for invalid in ["".into(), "  ".into(), "x".repeat(81)] {
            assert!(validate_webhook_name(&invalid).is_err());
            assert!(WebhookEdit::new().name(invalid).build().is_err());
        }
        assert!(validate_webhook_name(&"x".repeat(80)).is_ok());
        let value = serenity::json::to_value(
            WebhookEdit::new()
                .name("Renamed")
                .channel_id(ChannelId::new(7))
                .build()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(value["name"], "Renamed");
        assert_eq!(value["channel_id"], "7");
        let value = serenity::json::to_value(
            WebhookEdit::new()
                .channel_id(ChannelId::new(7))
                .build()
                .unwrap(),
        )
        .unwrap();
        assert!(value.get("name").is_none());
        assert!(value.get("avatar").is_none());
    }

    #[test]
    fn management_failures_and_edit_debug_never_include_credential_details() {
        let error = management_error(serenity::Error::Other(
            "https://discord.com/api/webhooks/123/SECRET",
        ));
        assert!(!format!("{error:?} {error}").contains("SECRET"));
        assert!(!format!("{:?}", WebhookEdit::new().name("SECRET")).contains("SECRET"));
    }

    #[test]
    fn constructors_validate_locally() {
        for host in [
            "discord.com",
            "discordapp.com",
            "canary.discord.com",
            "ptb.discord.com",
        ] {
            for path in ["api/webhooks", "api/v10/webhooks"] {
                assert!(
                    Webhook::from_url(format!("https://{host}/{path}/123/secret_abc-123")).is_ok()
                );
            }
        }
        assert!(Webhook::from_id_token(123, "secret_abc-123").is_ok());
        for url in [
            "http://discord.com/api/webhooks/123/SECRET",
            "https://evil.test/api/webhooks/123/SECRET",
            "https://discord.com.evil.test/api/webhooks/123/SECRET",
            "https://discord.com@evil.test/api/webhooks/123/SECRET",
            "https://discord.com:443/api/webhooks/123/SECRET",
            "https://discord.com/other/api/webhooks/123/SECRET",
            "https://discord.com/api/webhooks/0/SECRET",
            "https://discord.com/api/webhooks/18446744073709551616/SECRET",
            "https://discord.com/api/webhooks/+123/SECRET",
            "https://discord.com/api/webhooks/123/SECRET?wait=true",
            "https://discord.com/api/webhooks/123/SECRET#fragment",
            "https://discord.com/api/webhooks/123/SECRET/extra",
            "https://discord.com/api/webhooks/123/",
            "https://discord.com/api/webhooks/123/sec%72et",
        ] {
            let err = Webhook::from_url(url).unwrap_err();
            assert!(!format!("{err:?} {err}").contains("SECRET"));
        }
        for (id, token) in [
            (0, "SECRET"),
            (123, ""),
            (123, "SECRET/"),
            (123, "SECRET\n"),
            (123, "é"),
        ] {
            assert!(Webhook::from_id_token(id, token).is_err());
        }
    }

    #[test]
    fn debug_and_errors_redact_secrets() {
        let hook = Webhook::from_id_token(123, "SECRET")
            .unwrap()
            .username("SECRET")
            .avatar_url("https://example.test/SECRET");
        assert!(!format!("{hook:?}").contains("SECRET"));
        let err = request_error(serenity::Error::Other(
            "https://discord.com/api/webhooks/123/SECRET",
        ));
        assert!(!format!("{err:?} {err}").contains("SECRET"));
    }

    #[test]
    fn send_payloads_and_defaults() {
        let hook = Webhook::from_id_token(123, "secret").unwrap();
        let text = serenity::json::to_value(hook.execute_builder("hello")).unwrap();
        assert_eq!(text["content"], "hello");
        assert!(text.get("username").is_none());
        assert!(text.get("avatar_url").is_none());
        let hook = hook
            .username("Notifier")
            .avatar_url("https://example.test/avatar.png");
        let text = serenity::json::to_value(hook.execute_builder(String::from("owned"))).unwrap();
        assert_eq!(text["content"], "owned");
        assert_eq!(text["username"], "Notifier");
        assert_eq!(text["avatar_url"], "https://example.test/avatar.png");
        let embed =
            serenity::json::to_value(hook.execute_builder(Embed::new().title("Title"))).unwrap();
        assert_eq!(embed["embeds"][0]["title"], "Title");
    }

    #[test]
    fn edit_payload_replaces_content_type() {
        let text = serenity::json::to_value(Webhook::edit_builder("edited")).unwrap();
        assert_eq!(text["content"], "edited");
        assert_eq!(text["embeds"], serenity::json::json!([]));
        let embed =
            serenity::json::to_value(Webhook::edit_builder(Embed::new().title("Edited"))).unwrap();
        assert_eq!(embed["content"], "");
        assert_eq!(embed["embeds"][0]["title"], "Edited");
        assert!(embed.get("username").is_none());
    }
}

#[cfg(test)]
mod parity_tests {
    use super::*;

    #[test]
    fn parity_fixture_webhook_upload_and_thread_query() {
        let input: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/parity/webhook.input.json"))
                .unwrap();
        let hook = Webhook::from_id_token(123, "synthetic-fixture-token")
            .unwrap()
            .username(input["username"].as_str().unwrap())
            .in_thread(ChannelId::new(input["thread_id"].as_u64().unwrap()));
        let file = CreateAttachment::bytes(
            input["text"].as_str().unwrap().as_bytes(),
            input["filename"].as_str().unwrap(),
        );
        let request = hook.upload_builder(input["content"].as_str().unwrap(), vec![file.clone()]);
        let actual = serde_json::json!({
            "thread_id": hook.thread_id().unwrap(),
            "body": serde_json::to_value(request).unwrap(),
            "files": [{"filename":file.filename,"text":std::str::from_utf8(&file.data).unwrap()}]
        });
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/parity/webhook.expected.json"
        ))
        .unwrap();
        assert_eq!(actual, expected);
        assert!(!actual.to_string().contains("synthetic-fixture-token"));
    }
}
