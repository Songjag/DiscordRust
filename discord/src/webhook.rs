//! Token-authenticated Discord webhook messages, independent of a bot/gateway.
use std::sync::Arc;

use serenity::{
    builder::{EditWebhookMessage, ExecuteWebhook},
    http::Http,
    model::id::{MessageId, WebhookId},
};

use crate::{
    error::{Error, Result},
    ext::commands::context::{IntoSend, SendValue},
    model::Message,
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
        builder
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
                None,
                &self.token,
                true,
                vec![],
                &self.execute_builder(value),
            )
            .await
            .map_err(request_error)?
            .ok_or_else(|| Error::other("webhook returned no message"))
    }

    /// Replace a webhook message's text/embed; clears the previous content type.
    pub async fn edit(&self, message_id: MessageId, value: impl IntoSend) -> Result<Message> {
        self.http
            .edit_webhook_message(
                self.id,
                None,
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
            .delete_webhook_message(self.id, None, &self.token, message_id)
            .await
            .map_err(request_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Embed;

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
