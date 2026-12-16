//! Runtime for macro-generated views and modals.
//!
//! `#[view]` generates an [`InteractiveView`] impl; `#[modal]` generates a
//! [`ModalForm`] (+ [`ModalHandler`]) impl. The framework stores live views
//! in [`BotState`](crate::client::BotState), keyed by the ID of the message
//! carrying the components, and routes component interactions to them.
//! Modals are matched by `custom_id` through a pending-submission map.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serenity::builder::CreateActionRow;
use serenity::model::application::ModalInteraction;
use serenity::model::channel::Message;
use serenity::model::id::MessageId;
use tokio::sync::{Mutex, Notify, RwLock};

use crate::error::Result;
use crate::ext::commands::Context;

// ── View control (stop / wait) ────────────────────────────────────────────────

/// Shared stop signal for one live view instance.
pub struct ViewControl {
    stopped: AtomicBool,
    notify: Notify,
}

impl ViewControl {
    /// Create an active stop signal with no waiting tasks.
    pub fn new() -> Self {
        Self {
            stopped: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    /// Mark the view stopped and wake every `wait()`.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    /// Return whether the view has been stopped or timed out.
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Block until [`Self::stop`] is called (timeout also stops the view,
    /// via a framework task).
    pub async fn wait(&self) {
        loop {
            // Register before checking the flag: notify_waiters does not retain
            // permits, so checking first can lose a concurrent stop forever.
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_stopped() {
                return;
            }
            notified.await;
        }
    }
}

impl Default for ViewControl {
    fn default() -> Self {
        Self::new()
    }
}

// ── InteractiveView trait (implemented by `#[view]`) ──────────────────────────

/// A view whose components are declared as methods (`#[button]`,
/// `#[select]`) on the struct. Implemented by the `#[view]` macro — user
/// code never writes this impl by hand.
#[async_trait]
pub trait InteractiveView: Send + 'static {
    /// Struct name (for logging).
    fn name(&self) -> &'static str;
    /// How long the view stays active. `None` = no timeout.
    fn timeout(&self) -> Option<Duration>;
    /// The message components to attach when the view is sent.
    fn components(&self) -> Vec<CreateActionRow>;
    /// Route one component interaction. `custom_id` is the method name;
    /// `values` carries select-menu choices (empty for buttons).
    async fn on_component(
        &mut self,
        ctx: Context,
        custom_id: &str,
        values: Vec<String>,
    ) -> Result<()>;
    /// Called once when the view times out. Default: nothing.
    async fn on_timeout(&mut self, _ctx: Context) -> Result<()> {
        Ok(())
    }
    /// Persistent views survive bot restarts: their components carry
    /// `persist:{ViewName}:{method}` custom IDs and the dispatcher can
    /// rebuild the view from a registered factory when no live
    /// instance exists. Set by `#[view(persistent)]` on the impl.
    fn persistent(&self) -> bool {
        false
    }
}

#[async_trait]
impl InteractiveView for Box<dyn InteractiveView> {
    fn name(&self) -> &'static str {
        (**self).name()
    }

    fn timeout(&self) -> Option<Duration> {
        (**self).timeout()
    }

    fn components(&self) -> Vec<CreateActionRow> {
        (**self).components()
    }

    async fn on_component(
        &mut self,
        ctx: Context,
        custom_id: &str,
        values: Vec<String>,
    ) -> Result<()> {
        (**self).on_component(ctx, custom_id, values).await
    }

    async fn on_timeout(&mut self, ctx: Context) -> Result<()> {
        (**self).on_timeout(ctx).await
    }

    fn persistent(&self) -> bool {
        (**self).persistent()
    }
}

/// Builds a fresh instance of a persistent view (registered on the
/// bot with `Bot::add_persistent_view`).
pub type ViewFactory = Arc<dyn Fn() -> Arc<Mutex<dyn InteractiveView>> + Send + Sync>;

/// One live view, as stored in the view store.
#[derive(Clone)]
pub struct RegisteredView {
    /// Shared mutable view state used to dispatch component interactions.
    pub view: Arc<Mutex<dyn InteractiveView>>,
    /// Stop signal shared by the view handle and timeout task.
    pub control: Arc<ViewControl>,
}

/// Live views keyed by the ID of the message carrying their components.
pub type ViewStore = Arc<RwLock<HashMap<MessageId, RegisteredView>>>;

/// Handle to a sent view, returned by `Context::send_view`.
///
/// Keeps the view's state reachable after sending: `wait()` for it to
/// finish, then read the final state through `lock()`.
pub struct ViewHandle<V: InteractiveView> {
    view: Arc<Mutex<V>>,
    control: Arc<ViewControl>,
}

impl<V: InteractiveView> ViewHandle<V> {
    pub(crate) fn new(view: Arc<Mutex<V>>, control: Arc<ViewControl>) -> Self {
        Self { view, control }
    }

    /// Block until the view stops (a handler called `ctx.stop_view()`,
    /// or the timeout elapsed).
    pub async fn wait(&self) {
        self.control.wait().await;
    }

    /// Stop the view now (same effect as `ctx.stop_view()` in a handler).
    pub fn stop(&self) {
        self.control.stop();
    }

    /// Whether the view has stopped.
    pub fn is_stopped(&self) -> bool {
        self.control.is_stopped()
    }

    /// Lock the view state (e.g. to read the result after `wait()`).
    pub async fn lock(&self) -> tokio::sync::MutexGuard<'_, V> {
        self.view.lock().await
    }
}

// ── Modals ────────────────────────────────────────────────────────────────────

/// A modal form whose fields are text inputs. Implemented by the
/// `#[modal]` macro on the struct.
pub trait ModalForm: Sized + Send + 'static {
    /// Title shown at the top of the modal.
    fn title() -> &'static str;
    /// Struct name — the base of the generated `custom_id`.
    fn base_name() -> &'static str;
    /// Build the Discord modal payload for one opening.
    fn build(custom_id: &str) -> serenity::builder::CreateModal;
    /// Fill the struct from submitted inputs, keyed by field name.
    fn from_inputs(inputs: &HashMap<String, String>) -> Result<Self>;
}

/// The submit handler of a modal. Implemented by the `#[modal]` macro on
/// the impl block containing `on_submit`.
pub trait ModalHandler: Sized + Send + 'static {
    /// Called with the filled struct after the user submits the modal.
    fn on_submit(
        self,
        ctx: Context,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>>;
}

/// A modal submission in flight, delivered from the gateway dispatcher to
/// the `open_modal` call waiting for it.
pub struct PendingModal {
    /// Submitted field values, keyed by field name.
    pub inputs: HashMap<String, String>,
    /// The raw modal-submit interaction (for building the submit context).
    pub interaction: ModalInteraction,
    /// Serenity context of the gateway connection.
    pub serenity_ctx: serenity::client::Context,
}

/// Pending modal submissions keyed by the modal's `custom_id`.
pub struct ModalRegistration {
    /// User permitted to submit this pending modal.
    pub user_id: crate::model::UserId,
    /// Channel delivering the accepted submission to its waiting handler.
    pub sender: tokio::sync::oneshot::Sender<PendingModal>,
}

/// Shared pending-modal registrations keyed by their unique custom IDs.
pub type ModalStore = Arc<RwLock<HashMap<String, ModalRegistration>>>;

/// Shared UI registry. Clone this value, not the individual maps, into BotState.
#[derive(Clone, Default)]
pub struct UiRuntime {
    /// Live views indexed by the message carrying their components.
    pub views: ViewStore,
    /// Pending modal submissions indexed by their custom IDs.
    pub modals: ModalStore,
    persistent: Arc<RwLock<HashMap<String, ViewFactory>>>,
    dynamic: Arc<RwLock<Vec<super::DynamicItem>>>,
}

impl std::fmt::Debug for UiRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiRuntime").finish_non_exhaustive()
    }
}

impl UiRuntime {
    /// Append a dynamic handler; the first matching registration wins after views.
    pub async fn add_dynamic_item(&self, item: super::DynamicItem) {
        self.dynamic.write().await.push(item);
    }

    /// Re-register a stateless persistent view after a restart. Each message
    /// receives its own instance; state is never accidentally shared by users.
    pub async fn add_persistent_view<V: InteractiveView + Default>(&self) {
        let name = V::default().name().to_owned();
        let factory: ViewFactory = Arc::new(|| Arc::new(Mutex::new(V::default())));
        self.persistent.write().await.insert(name, factory);
    }

    /// Register an owned view and arrange timeout/store cleanup.
    pub(crate) async fn register<V: InteractiveView>(
        &self,
        message: Message,
        view: V,
        context: Context,
    ) -> ViewHandle<V> {
        let timeout = view.timeout();
        let view = Arc::new(Mutex::new(view));
        let control = self
            .register_dyn(message, view.clone(), timeout, context)
            .await;
        ViewHandle::new(view, control)
    }

    /// Register a boxed view (unified response builder); no handle is kept.
    pub(crate) async fn register_boxed(
        &self,
        message: Message,
        view: Box<dyn InteractiveView>,
        context: Context,
    ) {
        self.register(message, view, context).await;
    }

    async fn register_dyn(
        &self,
        message: Message,
        view: Arc<Mutex<dyn InteractiveView>>,
        timeout: Option<Duration>,
        context: Context,
    ) -> Arc<ViewControl> {
        let control = Arc::new(ViewControl::new());
        let registered = RegisteredView {
            view: view.clone(),
            control: control.clone(),
        };
        if let Some(previous) = self.views.write().await.insert(message.id, registered) {
            previous.control.stop();
        }
        let views = self.views.clone();
        let task_view = view.clone();
        let task_control = control.clone();
        tokio::spawn(async move {
            let timed_out = if let Some(timeout) = timeout {
                tokio::select! {
                    biased;
                    _ = task_control.wait() => false,
                    _ = tokio::time::sleep(timeout) => true,
                }
            } else {
                task_control.wait().await;
                false
            };
            // Serialize cleanup with callbacks, so an in-flight edit cannot
            // restore components after the timeout removed them.
            let mut view = task_view.lock().await;
            let mut store = views.write().await;
            let owns_message = store
                .get(&message.id)
                .is_some_and(|v| Arc::ptr_eq(&v.control, &task_control));
            if owns_message {
                store.remove(&message.id);
            }
            drop(store);
            if timed_out && owns_message && !task_control.is_stopped() {
                // Interaction webhooks also support ephemeral view messages.
                let cleanup = if let Some(interaction) = &context.interaction {
                    interaction
                        .clear_components(&context.http, message.id)
                        .await
                } else {
                    message
                        .channel_id
                        .edit_message(
                            &context.http,
                            message.id,
                            serenity::builder::EditMessage::new().components(Vec::new()),
                        )
                        .await
                        .map_err(crate::error::ApiError)
                        .map_err(crate::error::Error::from)
                };
                if let Err(error) = cleanup {
                    tracing::warn!(%error, "could not remove timed out view components");
                }
                if let Err(error) = view.on_timeout(context).await {
                    tracing::warn!(%error, "view timeout handler failed");
                }
            }
            task_control.stop();
        });
        control
    }

    /// Dispatch a component using the unified Context. Returns false if no
    /// live view, persistent factory or dynamic handler owns the interaction.
    pub async fn dispatch_component(
        &self,
        interaction: serenity::model::application::ComponentInteraction,
        state: Arc<crate::client::BotState>,
        serenity_ctx: serenity::client::Context,
    ) -> Result<bool> {
        use serenity::model::application::ComponentInteractionDataKind as Kind;
        let message_id = interaction.message.id;
        let existing = self.views.read().await.get(&message_id).cloned();
        let registered = if let Some(view) = existing {
            view
        } else {
            let Some((name, _)) = persistent_custom_id(&interaction.data.custom_id) else {
                return self
                    .dispatch_dynamic(interaction, state, serenity_ctx)
                    .await;
            };
            let factory = self.persistent.read().await.get(name).cloned();
            let Some(factory) = factory else {
                return self
                    .dispatch_dynamic(interaction, state, serenity_ctx)
                    .await;
            };
            let registered = RegisteredView {
                view: factory(),
                control: Arc::new(ViewControl::new()),
            };
            // Another interaction may have initialized this message meanwhile.
            self.views
                .write()
                .await
                .entry(message_id)
                .or_insert(registered)
                .clone()
        };
        let custom_id = persistent_custom_id(&interaction.data.custom_id)
            .map(|(_, method)| method)
            .unwrap_or(&interaction.data.custom_id)
            .to_owned();
        let values = match &interaction.data.kind {
            Kind::StringSelect { values } => values.clone(),
            Kind::UserSelect { values } => values.iter().map(ToString::to_string).collect(),
            Kind::RoleSelect { values } => values.iter().map(ToString::to_string).collect(),
            Kind::MentionableSelect { values } => values.iter().map(ToString::to_string).collect(),
            Kind::ChannelSelect { values } => values.iter().map(ToString::to_string).collect(),
            _ => Vec::new(),
        };
        let context =
            Context::new_component(interaction, state, serenity_ctx, registered.control.clone());
        let mut view = registered.view.lock().await;
        if registered.control.is_stopped() {
            context.respond("This view is no longer active.").await?;
            return Ok(true);
        }
        let result = view.on_component(context.clone(), &custom_id, values).await;
        // Handlers that only mutate state or stop still need an acknowledgement.
        let ack = context.defer_update().await;
        result?;
        ack?;
        Ok(true)
    }

    async fn dispatch_dynamic(
        &self,
        interaction: serenity::model::application::ComponentInteraction,
        state: Arc<crate::client::BotState>,
        serenity_ctx: serenity::client::Context,
    ) -> Result<bool> {
        let matched =
            super::dynamic::first_match(&self.dynamic.read().await, &interaction.data.custom_id);
        let Some((item, captures)) = matched else {
            return Ok(false);
        };
        let context = Context::new_component(
            interaction,
            state,
            serenity_ctx,
            Arc::new(ViewControl::new()),
        );
        let result = item.dispatch(context.clone(), captures).await;
        let ack = context.defer_update().await;
        result?;
        ack?;
        Ok(true)
    }

    /// Deliver a modal submission to the task created by open_modal.
    pub async fn dispatch_modal(
        &self,
        interaction: ModalInteraction,
        serenity_ctx: serenity::client::Context,
    ) -> Result<bool> {
        let mut modals = self.modals.write().await;
        let id = &interaction.data.custom_id;
        if !modals
            .get(id)
            .is_some_and(|entry| entry.user_id == interaction.user.id)
        {
            return Ok(false);
        }
        let entry = modals.remove(id).expect("entry checked under write lock");
        drop(modals);
        let inputs = modal_inputs(&interaction);
        Ok(entry
            .sender
            .send(PendingModal {
                inputs,
                interaction,
                serenity_ctx,
            })
            .is_ok())
    }
}

/// Accept the current stable ID format and the original design's spelling.
pub fn persistent_custom_id(custom_id: &str) -> Option<(&str, &str)> {
    let rest = custom_id
        .strip_prefix("persist:")
        .or_else(|| custom_id.strip_prefix("v1p:"))?;
    let (name, method) = rest.split_once(':')?;
    (!name.is_empty() && !method.is_empty()).then_some((name, method))
}

/// Extract `(custom_id → value)` pairs from a modal-submit interaction.
pub fn modal_inputs(interaction: &ModalInteraction) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for row in &interaction.data.components {
        for component in &row.components {
            if let serenity::model::application::ActionRowComponent::InputText(input) = component {
                out.insert(
                    input.custom_id.clone(),
                    input.value.clone().unwrap_or_default(),
                );
            }
        }
    }
    out
}

/// The message a component interaction was received on (for view lookup).
pub fn component_message(
    interaction: &serenity::model::application::ComponentInteraction,
) -> &Message {
    &interaction.message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dynamic_registry_is_shared_and_preserves_registration_order() {
        let runtime = UiRuntime::default();
        let clone = runtime.clone();
        runtime
            .add_dynamic_item(
                super::super::DynamicItem::new("item:(?<first>.+)", |_, _| async { Ok(()) })
                    .unwrap(),
            )
            .await;
        clone
            .add_dynamic_item(
                super::super::DynamicItem::new("item:(?<second>[0-9]+)", |_, _| async { Ok(()) })
                    .unwrap(),
            )
            .await;
        let (_, captures) =
            super::super::dynamic::first_match(&clone.dynamic.read().await, "item:123").unwrap();
        assert_eq!(captures.name("first"), Some("123"));
        assert_eq!(captures.name("second"), None);
        assert!(
            super::super::dynamic::first_match(&runtime.dynamic.read().await, "other:123")
                .is_none()
        );
    }

    #[tokio::test]
    async fn view_control_wait_returns_after_stop() {
        let control = Arc::new(ViewControl::new());
        assert!(!control.is_stopped());
        let waiter = {
            let control = Arc::clone(&control);
            tokio::spawn(async move { control.wait().await })
        };
        control.stop();
        assert!(control.is_stopped());
        waiter.await.unwrap();
    }

    #[tokio::test]
    async fn view_control_wait_is_immediate_when_already_stopped() {
        let control = ViewControl::new();
        control.stop();
        control.wait().await; // must not hang
    }

    #[tokio::test]
    async fn view_control_stop_releases_every_waiter() {
        let control = Arc::new(ViewControl::new());
        let mut waiters = Vec::new();
        for _ in 0..16 {
            let control = control.clone();
            waiters.push(tokio::spawn(async move { control.wait().await }));
        }
        tokio::task::yield_now().await;
        control.stop();
        control.stop(); // stopping is idempotent
        for waiter in waiters {
            tokio::time::timeout(Duration::from_secs(1), waiter)
                .await
                .unwrap()
                .unwrap();
        }
    }

    #[test]
    fn persistent_ids_accept_current_and_legacy_formats() {
        assert_eq!(
            persistent_custom_id("persist:Roles:pick"),
            Some(("Roles", "pick"))
        );
        assert_eq!(
            persistent_custom_id("v1p:Roles:pick"),
            Some(("Roles", "pick"))
        );
        for invalid in [
            "Roles:pick",
            "persist:Roles",
            "persist::pick",
            "persist:Roles:",
        ] {
            assert_eq!(persistent_custom_id(invalid), None);
        }
    }
}
