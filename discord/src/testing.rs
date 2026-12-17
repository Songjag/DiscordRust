//! Offline test doubles for command handlers (feature `testing`).
//!
//! [`MockContext`] builds a real [`Context`] whose outbound calls
//! (`send`, `reply`, `respond`, `send_ephemeral`, `send_components_v2`,
//! `respond_components_v2`, `edit_response`) are recorded instead of
//! hitting Discord, so cog and command logic can be unit-tested without a
//! gateway connection:
//!
//! ```rust
//! # #[cfg(feature = "testing")]
//! # async fn example() -> discord::error::Result<()> {
//! use discord::testing::MockContext;
//!
//! let mock = MockContext::builder().author_id(42).args("2 3").build();
//! let ctx = mock.context();
//! ctx.send(format!("sum: {}", ctx.args())).await?;
//! assert_eq!(mock.last_content().as_deref(), Some("sum: 2 3"));
//! # Ok(())
//! # }
//! ```
//!
//! Enable it in dev-dependencies so production builds pay nothing:
//! `discord = { version = "0.1.0", features = ["testing"] }`.

use std::sync::Arc;

use crate::client::BotState;
use crate::ext::commands::context::TestSink;
use crate::ext::commands::Context;
use crate::model::{ChannelId, GuildId, User, UserId};

/// Which outbound call a [`RecordedMessage`] came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordedKind {
    /// `Context::send`.
    Send,
    /// `Context::reply`.
    Reply,
    /// `Context::respond` / `Context::send_ephemeral`.
    Ephemeral,
    /// `Context::send_components_v2` / `Context::respond_components_v2`.
    ComponentsV2,
    /// `Context::edit_response`.
    EditResponse,
}

impl From<crate::ext::commands::context::RecordedKind> for RecordedKind {
    fn from(kind: crate::ext::commands::context::RecordedKind) -> Self {
        match kind {
            crate::ext::commands::context::RecordedKind::Send => Self::Send,
            crate::ext::commands::context::RecordedKind::Reply => Self::Reply,
            crate::ext::commands::context::RecordedKind::Ephemeral => Self::Ephemeral,
            crate::ext::commands::context::RecordedKind::ComponentsV2 => Self::ComponentsV2,
            crate::ext::commands::context::RecordedKind::EditResponse => Self::EditResponse,
        }
    }
}

/// One outbound call recorded by a [`MockContext`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedMessage {
    /// Which `Context` method produced this call.
    pub kind: RecordedKind,
    /// Plain-text content, when the call carried any.
    pub content: Option<String>,
    /// Embed title, when the call carried an embed with one.
    pub embed_title: Option<String>,
    /// Embed description, when the call carried an embed with one.
    pub embed_description: Option<String>,
    /// Whether the call was ephemeral (only visible to the invoker).
    pub ephemeral: bool,
}

/// Builder for [`MockContext`]; every field has a usable default.
#[derive(Clone, Debug)]
pub struct MockContextBuilder {
    author_id: u64,
    author_name: String,
    guild_id: Option<u64>,
    channel_id: u64,
    args: String,
    invoked_with: String,
    interaction: bool,
}

impl Default for MockContextBuilder {
    fn default() -> Self {
        Self {
            author_id: 1,
            author_name: "mock-user".to_owned(),
            guild_id: Some(2),
            channel_id: 3,
            args: String::new(),
            invoked_with: "mock".to_owned(),
            interaction: false,
        }
    }
}

impl MockContextBuilder {
    /// Set the invoking user's ID.
    pub fn author_id(mut self, id: u64) -> Self {
        self.author_id = id;
        self
    }

    /// Set the invoking user's name.
    pub fn author_name(mut self, name: impl Into<String>) -> Self {
        self.author_name = name.into();
        self
    }

    /// Set the guild ID, or `None` for a DM context.
    pub fn guild_id(mut self, id: Option<u64>) -> Self {
        self.guild_id = id;
        self
    }

    /// Set the channel ID.
    pub fn channel_id(mut self, id: u64) -> Self {
        self.channel_id = id;
        self
    }

    /// Set the raw prefix-argument string (`Context::args`).
    pub fn args(mut self, args: impl Into<String>) -> Self {
        self.args = args.into();
        self
    }

    /// Set the invoked command name (`Context::invoked_with`).
    pub fn invoked_with(mut self, name: impl Into<String>) -> Self {
        self.invoked_with = name.into();
        self
    }

    /// Mark the context as an interaction (`Context::is_interaction`).
    pub fn interaction(mut self, interaction: bool) -> Self {
        self.interaction = interaction;
        self
    }

    /// Build the mock context.
    pub fn build(self) -> MockContext {
        let mut author = User::default();
        author.id = UserId::new(self.author_id);
        author.name = self.author_name;
        let sink = Arc::new(TestSink {
            author,
            guild_id: self.guild_id.map(GuildId::new),
            channel_id: ChannelId::new(self.channel_id),
            interaction: self.interaction,
            recorded: std::sync::Mutex::new(Vec::new()),
        });
        let http = Arc::new(serenity::http::Http::new("mock-context-offline"));
        let cache = Arc::new(serenity::cache::Cache::default());
        let state = Arc::new(BotState::new(
            crate::http::Http::new(http.clone()),
            crate::cache::Cache::new(cache.clone()),
            vec![],
        ));
        let context = Context::new_test(
            sink.clone(),
            self.args,
            self.invoked_with,
            state,
            http,
            cache,
        );
        MockContext { context, sink }
    }
}

/// A [`Context`] test double plus its recording sink.
///
/// Clone the inner context with [`MockContext::context`] and pass it to the
/// handler under test; assertions read [`MockContext::sent`].
pub struct MockContext {
    context: Context,
    sink: Arc<TestSink>,
}

impl MockContext {
    /// Start building a mock context.
    pub fn builder() -> MockContextBuilder {
        MockContextBuilder::default()
    }

    /// The context to pass to the handler under test. Clones share the
    /// same recording sink.
    pub fn context(&self) -> Context {
        self.context.clone()
    }

    /// Every outbound call recorded so far, in order.
    pub fn sent(&self) -> Vec<RecordedMessage> {
        self.sink
            .recorded
            .lock()
            .expect("test sink mutex poisoned")
            .iter()
            .map(|recorded| RecordedMessage {
                kind: recorded.kind.into(),
                content: recorded.content.clone(),
                embed_title: recorded.embed.as_ref().and_then(|e| e.title.clone()),
                embed_description: recorded.embed.as_ref().and_then(|e| e.description.clone()),
                ephemeral: recorded.ephemeral,
            })
            .collect()
    }

    /// Content of the most recent recorded call, if it carried text.
    pub fn last_content(&self) -> Option<String> {
        self.sent()
            .last()
            .and_then(|message| message.content.clone())
    }

    /// Forget all recorded calls.
    pub fn clear(&self) {
        self.sink
            .recorded
            .lock()
            .expect("test sink mutex poisoned")
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{MockContext, RecordedKind};
    use crate::model::Embed;
    use crate::ui::components_v2::{ComponentsV2, TextDisplay};

    #[tokio::test]
    async fn records_send_reply_and_ephemeral() {
        let mock = MockContext::builder()
            .author_id(42)
            .author_name("weita")
            .args("2 3")
            .invoked_with("add")
            .build();
        let ctx = mock.context();
        assert_eq!(ctx.author_id().get(), 42);
        assert_eq!(ctx.author().name, "weita");
        assert_eq!(ctx.args(), "2 3");
        assert!(!ctx.is_interaction());
        ctx.send("sum: 5").await.unwrap();
        ctx.reply("done").await.unwrap();
        ctx.respond("only you").await.unwrap();
        let sent = mock.sent();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0].kind, RecordedKind::Send);
        assert_eq!(sent[1].kind, RecordedKind::Reply);
        assert_eq!(sent[2].kind, RecordedKind::Ephemeral);
        assert!(sent[2].ephemeral);
        assert_eq!(mock.last_content().as_deref(), Some("only you"));
    }

    #[tokio::test]
    async fn records_embeds_and_components_v2() {
        let mock = MockContext::builder()
            .interaction(true)
            .guild_id(None)
            .build();
        let ctx = mock.context();
        assert!(ctx.is_interaction());
        assert_eq!(ctx.guild_id(), None);
        ctx.send(Embed::new().title("Pong!").description("12 ms"))
            .await
            .unwrap();
        ctx.respond_components_v2(ComponentsV2::new().component(TextDisplay::new("layout")))
            .await
            .unwrap();
        ctx.edit_response("edited").await.unwrap();
        // view(layout) routes as Components V2, like discord.py LayoutView.
        ctx.response()
            .view(ComponentsV2::new().component(TextDisplay::new("via view")))
            .send()
            .await
            .unwrap();
        let sent = mock.sent();
        assert_eq!(sent[0].embed_title.as_deref(), Some("Pong!"));
        assert_eq!(sent[0].embed_description.as_deref(), Some("12 ms"));
        assert_eq!(sent[1].kind, RecordedKind::ComponentsV2);
        assert_eq!(sent[2].kind, RecordedKind::EditResponse);
        assert_eq!(sent[3].kind, RecordedKind::ComponentsV2);
        mock.clear();
        assert!(mock.sent().is_empty());
    }
}
