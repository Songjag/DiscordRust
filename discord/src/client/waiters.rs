//! Internal waiters for event-driven commands.

use crate::error::{Error, Result};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;

type Check<T> = Arc<dyn Fn(&T) -> bool + Send + Sync>;
struct Entry<T> {
    check: Check<T>,
    tx: oneshot::Sender<T>,
    deadline: Option<tokio::time::Instant>,
    expiry: Option<tokio::task::AbortHandle>,
}

struct Pending<T> {
    next: u64,
    entries: HashMap<u64, Entry<T>>,
    closed: bool,
}

pub(crate) struct Waiters<T>(Arc<Mutex<Pending<T>>>);

impl<T: Clone + Send + 'static> Waiters<T> {
    /// Register a waiter that resolves when an event matching `check` arrives.
    // Registration happens synchronously so callers can subscribe before sending a prompt.
    pub(crate) fn wait(
        &self,
        check: impl Fn(&T) -> bool + Send + Sync + 'static,
        timeout: Duration,
    ) -> impl Future<Output = Result<T>> + Send + '_
    where
        T: Send,
    {
        let deadline = tokio::time::Instant::now().checked_add(timeout);
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut pending = self.0.lock().unwrap();
            let id = pending.next;
            pending.next += 1;
            if !pending.closed && deadline.is_some() {
                let weak = Arc::downgrade(&self.0);
                let expiry = deadline.and_then(|deadline| {
                    let runtime = tokio::runtime::Handle::try_current().ok()?;
                    Some(
                        runtime
                            .spawn(async move {
                                tokio::time::sleep_until(deadline).await;
                                if let Some(pending) = weak.upgrade() {
                                    pending.lock().unwrap().entries.remove(&id);
                                }
                            })
                            .abort_handle(),
                    )
                });
                pending.entries.insert(
                    id,
                    Entry {
                        check: Arc::new(check),
                        tx,
                        deadline,
                        expiry,
                    },
                );
            }
            id
        };
        let registration = Registration(self.0.clone(), id);
        async move {
            let _registration = registration;
            let deadline = deadline.ok_or_else(|| Error::other("event timeout is too large"))?;
            tokio::time::timeout_at(deadline, rx)
                .await
                .map_err(|_| Error::WaitTimeout)?
                .map_err(|_| {
                    if tokio::time::Instant::now() >= deadline {
                        Error::WaitTimeout
                    } else {
                        Error::other("event waiter closed (bot shutdown)")
                    }
                })
        }
    }

    pub(crate) fn close(&self) {
        let entries = {
            let mut pending = self.0.lock().unwrap();
            pending.closed = true;
            std::mem::take(&mut pending.entries)
        };
        for entry in entries.into_values() {
            if let Some(expiry) = entry.expiry {
                expiry.abort();
            }
        }
    }

    pub(crate) fn reopen(&self) {
        self.0.lock().unwrap().closed = false;
    }

    /// Dispatch an event to all matching waiters.
    pub(crate) fn dispatch(&self, event: &T) {
        let checks: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .entries
            .iter()
            .filter(|(_, entry)| {
                entry
                    .deadline
                    .is_some_and(|deadline| deadline > tokio::time::Instant::now())
            })
            .map(|(&id, entry)| (id, entry.check.clone()))
            .collect();
        for (id, check) in checks {
            if check(event) {
                let entry = self.0.lock().unwrap().entries.remove(&id);
                if let Some(entry) = entry {
                    if let Some(expiry) = entry.expiry {
                        expiry.abort();
                    }
                    let _ = entry.tx.send(event.clone());
                }
            }
        }
    }
}

impl<T> Default for Waiters<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Pending {
            next: 0,
            entries: HashMap::new(),
            closed: false,
        })))
    }
}
impl<T> std::fmt::Debug for Waiters<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Waiters")
            .field("pending", &self.0.lock().unwrap().entries.len())
            .finish()
    }
}
struct Registration<T>(Arc<Mutex<Pending<T>>>, u64);
impl<T> Drop for Registration<T> {
    fn drop(&mut self) {
        if let Some(entry) = self.0.lock().unwrap().entries.remove(&self.1) {
            if let Some(expiry) = entry.expiry {
                expiry.abort();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_outside_a_runtime_preserves_the_legacy_nonpanicking_api() {
        let events = Waiters::<u8>::default();
        let pending = events.wait(|_| true, Duration::from_secs(60));
        assert_eq!(events.0.lock().unwrap().entries.len(), 1);
        drop(pending);
        assert!(events.0.lock().unwrap().entries.is_empty());
    }

    #[tokio::test]
    async fn expiry_cleans_up_even_when_the_wait_future_is_not_polled() {
        let events = Waiters::<u8>::default();
        let pending = events.wait(|_| true, Duration::from_millis(1));
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(events.0.lock().unwrap().entries.is_empty());
        assert!(matches!(pending.await, Err(Error::WaitTimeout)));
    }

    #[tokio::test]
    async fn invalid_timeout_never_registers_and_drop_cancels_the_expiry_task() {
        let events = Waiters::<u8>::default();
        let invalid = events.wait(|_| true, Duration::MAX);
        assert!(events.0.lock().unwrap().entries.is_empty());
        assert!(invalid.await.is_err());
        let pending = events.wait(|_| true, Duration::from_secs(60));
        assert_eq!(events.0.lock().unwrap().entries.len(), 1);
        drop(pending);
        assert!(events.0.lock().unwrap().entries.is_empty());
    }
    #[tokio::test]
    async fn independent_waiters_match_timeout_and_unregister_on_drop() {
        let events = Waiters::default();
        let cancel = events.wait(|_| true, Duration::from_secs(1));
        drop(cancel);
        assert!(events.0.lock().unwrap().entries.is_empty());
        let first = events.wait(|n| *n == 2, Duration::from_secs(1));
        let second = events.wait(|n| *n > 1, Duration::from_secs(1));
        let unmatched = events.wait(|n| *n == 3, Duration::ZERO);
        events.dispatch(&1);
        assert_eq!(events.0.lock().unwrap().entries.len(), 3);
        events.dispatch(&2);
        assert_eq!(first.await.unwrap(), 2);
        assert_eq!(second.await.unwrap(), 2);
        assert!(matches!(unmatched.await, Err(Error::WaitTimeout)));
        assert!(events.0.lock().unwrap().entries.is_empty());
    }

    #[tokio::test]
    async fn shutdown_cancels_pending_and_future_registrations_until_reopened() {
        let events = Waiters::<u8>::default();
        let pending = events.wait(|_| true, Duration::from_secs(60));
        events.close();
        assert!(events.0.lock().unwrap().entries.is_empty());
        assert!(pending.await.is_err());
        assert!(events
            .wait(|_| true, Duration::from_secs(60))
            .await
            .is_err());
        events.reopen();
        let next = events.wait(|n| *n == 7, Duration::from_secs(1));
        events.dispatch(&7);
        assert_eq!(next.await.unwrap(), 7);
    }

    #[tokio::test]
    async fn gateway_events_filter_independently_and_drop_cancels_without_polling() {
        use crate::model::GatewayEvent;
        let events = Waiters::<GatewayEvent>::default();
        let event: GatewayEvent = serde_json::from_value(serde_json::json!({
            "t": "MESSAGE_UPDATE", "d": {"id":"1", "channel_id":"2", "content":"edited"}
        }))
        .unwrap();
        let edit = events.wait(
            |e| matches!(e, GatewayEvent::MessageUpdate(_)),
            Duration::from_secs(1),
        );
        let cancel = events.wait(|_| true, Duration::from_secs(1));
        drop(cancel);
        let timeout = events.wait(
            |e| matches!(e, GatewayEvent::MessageDelete(_)),
            Duration::from_millis(1),
        );
        events.dispatch(&event);
        assert!(matches!(
            edit.await.unwrap(),
            GatewayEvent::MessageUpdate(_)
        ));
        assert!(matches!(timeout.await, Err(Error::WaitTimeout)));
        assert!(events.0.lock().unwrap().entries.is_empty());
    }
}
