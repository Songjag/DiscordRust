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
}

struct Pending<T> {
    next: u64,
    entries: HashMap<u64, Entry<T>>,
}

pub(crate) struct Waiters<T>(Mutex<Pending<T>>);

impl<T: Clone> Waiters<T> {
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
            pending.entries.insert(
                id,
                Entry {
                    check: Arc::new(check),
                    tx,
                    deadline,
                },
            );
            id
        };
        let registration = Registration(self, id);
        async move {
            let _registration = registration;
            let deadline = deadline.ok_or_else(|| Error::other("event timeout is too large"))?;
            tokio::time::timeout_at(deadline, rx)
                .await
                .map_err(|_| Error::WaitTimeout)?
                .map_err(|_| Error::other("event waiter closed"))
        }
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
                    let _ = entry.tx.send(event.clone());
                }
            }
        }
    }
}

impl<T> Default for Waiters<T> {
    fn default() -> Self {
        Self(Mutex::new(Pending {
            next: 0,
            entries: HashMap::new(),
        }))
    }
}
impl<T> std::fmt::Debug for Waiters<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Waiters")
            .field("pending", &self.0.lock().unwrap().entries.len())
            .finish()
    }
}
struct Registration<'a, T>(&'a Waiters<T>, u64);
impl<T> Drop for Registration<'_, T> {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().entries.remove(&self.1);
    }
}

#[cfg(test)]
#[allow(missing_docs)]
mod tests {
    use super::*;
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
}
