//! Repeating background tasks tied to a bot run.

use crate::{
    client::BotState,
    error::{Error, Result},
};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex as SyncMutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{watch, Mutex},
    task::JoinHandle,
    time::Instant,
};

/// Asynchronous task callback receiving the bot's shared state.
pub type TaskCallback =
    Arc<dyn Fn(Arc<BotState>) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> + Send + Sync>;
/// Asynchronous error hook receiving the shared state and callback error.
pub type TaskErrorHandler =
    Arc<dyn Fn(Arc<BotState>, Error) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;
/// Predicate identifying callback errors that should retry with backoff.
pub type ExceptionPredicate = fn(&Error) -> bool;

#[derive(Clone, Copy)]
enum Schedule {
    Interval(Duration),
    DailyUtc(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Control {
    Run,
    Stop,
    Cancel,
}

#[derive(Default)]
struct Progress {
    running: bool,
    count: usize,
    failed: bool,
    next: Option<Instant>,
}

/// A cloneable repeating task registered on a bot and controlled within a gateway run.
///
/// ```
/// use discord::prelude::*;
/// use std::sync::Arc;
///
/// #[r#loop(minutes = 5)]
/// async fn reminder(_state: Arc<BotState>) -> Result<()> {
///     Ok(())
/// }
///
/// # fn example() -> Result<()> {
/// let mut bot = Bot::new("!");
/// bot.add_task(reminder()?)?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct TaskLoop(Arc<Task>);
struct Task {
    name: String,
    schedule: watch::Sender<Schedule>,
    callback: TaskCallback,
    before: Option<TaskCallback>,
    after: Option<TaskCallback>,
    on_error: Option<TaskErrorHandler>,
    predicates: SyncMutex<Vec<ExceptionPredicate>>,
    progress: SyncMutex<Progress>,
    session: Mutex<Option<Session>>,
}
struct Session {
    state: Arc<BotState>,
    shutdown: watch::Receiver<bool>,
    worker: Option<Worker>,
}
struct Worker {
    control: watch::Sender<Control>,
    done: watch::Receiver<()>,
    join: JoinHandle<()>,
}
struct Running(Arc<Task>, watch::Sender<()>);
impl Drop for Running {
    fn drop(&mut self) {
        let mut progress = self.0.progress.lock().unwrap();
        progress.running = false;
        progress.next = None;
        self.1.send_replace(());
    }
}

impl TaskLoop {
    /// Create an interval task; reject zero periods and run immediately when started.
    pub fn new(name: impl Into<String>, period: Duration, callback: TaskCallback) -> Result<Self> {
        validate_interval(period)?;
        Ok(Self::build(
            name.into(),
            Schedule::Interval(period),
            callback,
        ))
    }

    /// Run at HH:MM UTC every day. Unlike interval loops, the first run waits.
    pub fn daily_utc(
        name: impl Into<String>,
        hour: u32,
        minute: u32,
        callback: TaskCallback,
    ) -> Result<Self> {
        if hour >= 24 || minute >= 60 {
            return Err(Error::other(
                "daily UTC time must be between 00:00 and 23:59",
            ));
        }
        Ok(Self::build(
            name.into(),
            Schedule::DailyUtc(hour * 3600 + minute * 60),
            callback,
        ))
    }

    fn build(name: String, schedule: Schedule, callback: TaskCallback) -> Self {
        Self(Arc::new(Task {
            name,
            schedule: watch::channel(schedule).0,
            callback,
            before: None,
            after: None,
            on_error: None,
            predicates: SyncMutex::default(),
            progress: SyncMutex::default(),
            session: Mutex::new(None),
        }))
    }

    // Used by the macro before the task is shared/registered.
    #[doc(hidden)]
    pub fn configure_hooks(
        &mut self,
        before: Option<TaskCallback>,
        after: Option<TaskCallback>,
        on_error: Option<TaskErrorHandler>,
    ) {
        let Some(task) = Arc::get_mut(&mut self.0) else {
            return;
        };
        task.before = before;
        task.after = after;
        task.on_error = on_error;
    }

    /// Return the task's unique registration name.
    pub fn name(&self) -> &str {
        &self.0.name
    }
    /// Return whether the task is running, including asynchronous cleanup.
    pub fn is_running(&self) -> bool {
        self.0.progress.lock().unwrap().running
    }
    /// Number of completed callback attempts in this run, including returned errors.
    pub fn count(&self) -> usize {
        self.0.progress.lock().unwrap().count
    }
    /// Whether the most recent completed callback attempt returned an error.
    pub fn failed(&self) -> bool {
        self.0.progress.lock().unwrap().failed
    }
    /// Monotonic deadline while sleeping; `None` while executing or stopped.
    pub fn next_iteration(&self) -> Option<Instant> {
        self.0.progress.lock().unwrap().next
    }

    /// Change a relative schedule, recalculating an in-progress interval sleep.
    pub fn change_interval(&self, period: Duration) -> Result<()> {
        validate_interval(period)?;
        if !self.0.schedule.send_if_modified(|schedule| match schedule {
            Schedule::Interval(_) => {
                *schedule = Schedule::Interval(period);
                true
            }
            Schedule::DailyUtc(_) => false,
        }) {
            return Err(Error::other(
                "cannot change a fixed UTC schedule to a relative interval",
            ));
        }
        Ok(())
    }

    /// Register an error predicate for retry with backoff instead of the normal error hook.
    pub fn add_exception_type(&self, predicate: ExceptionPredicate) {
        let mut predicates = self.0.predicates.lock().unwrap();
        if !predicates
            .iter()
            .any(|p| std::ptr::fn_addr_eq(*p, predicate))
        {
            predicates.push(predicate);
        }
    }
    /// Remove a retry predicate and return whether it was registered.
    pub fn remove_exception_type(&self, predicate: ExceptionPredicate) -> bool {
        let mut predicates = self.0.predicates.lock().unwrap();
        let len = predicates.len();
        predicates.retain(|p| !std::ptr::fn_addr_eq(*p, predicate));
        predicates.len() != len
    }
    /// Remove every registered retry predicate.
    pub fn clear_exception_types(&self) {
        self.0.predicates.lock().unwrap().clear();
    }

    /// Start or restart a task attached to a bot run; return false when unavailable or already running.
    pub async fn start(&self) -> bool {
        self.0
            .session
            .lock()
            .await
            .as_mut()
            .is_some_and(|session| self.start_worker(session))
    }
    /// Finish the in-flight callback and run cleanup before returning.
    pub async fn stop(&self) -> bool {
        self.signal(Control::Stop).await
    }
    /// Drop the in-flight callback future and run cleanup before returning.
    pub async fn cancel(&self) -> bool {
        self.signal(Control::Cancel).await
    }
    async fn signal(&self, mode: Control) -> bool {
        let (changed, mut done, own_worker) = {
            let slot = self.0.session.lock().await;
            let Some(worker) = slot.as_ref().and_then(|session| session.worker.as_ref()) else {
                return false;
            };
            if !self.is_running() {
                return false;
            }
            let changed = worker.control.send_if_modified(|control| {
                if *control >= mode {
                    return false;
                }
                *control = mode;
                true
            });
            (
                changed,
                worker.done.clone(),
                tokio::task::try_id() == Some(worker.join.id()),
            )
        };
        if !own_worker {
            let _ = done.changed().await;
        }
        changed
    }

    fn start_worker(&self, session: &mut Session) -> bool {
        if shutting_down(&session.shutdown) || self.is_running() {
            return false;
        }
        let (control, rx) = watch::channel(Control::Run);
        let (done, completion) = watch::channel(());
        *self.0.progress.lock().unwrap() = Progress {
            running: true,
            ..Progress::default()
        };
        let guard = Running(self.0.clone(), done);
        let join = tokio::spawn(run(
            guard,
            session.state.clone(),
            session.shutdown.clone(),
            rx,
        ));
        session.worker = Some(Worker {
            control,
            done: completion,
            join,
        });
        true
    }

    pub(crate) async fn ready(&self, state: Arc<BotState>, shutdown: watch::Receiver<bool>) {
        let mut slot = self.0.session.lock().await;
        if shutting_down(&shutdown)
            || slot
                .as_ref()
                .is_some_and(|old| old.shutdown.same_channel(&shutdown) || self.is_running())
        {
            return;
        }
        self.start_worker(slot.insert(Session {
            state,
            shutdown,
            worker: None,
        }));
    }
    pub(crate) async fn detach(&self, shutdown: &watch::Receiver<bool>) {
        let done = {
            let slot = self.0.session.lock().await;
            let Some(session) = slot.as_ref().filter(|s| s.shutdown.same_channel(shutdown)) else {
                return;
            };
            session.worker.as_ref().map(|worker| {
                worker.control.send_replace(Control::Cancel);
                worker.done.clone()
            })
        };
        if let Some(mut done) = done {
            let _ = done.changed().await;
        }
        let mut slot = self.0.session.lock().await;
        if slot
            .as_ref()
            .is_some_and(|s| s.shutdown.same_channel(shutdown))
        {
            *slot = None;
        }
    }
}

fn validate_interval(period: Duration) -> Result<()> {
    if period.is_zero() || Instant::now().checked_add(period).is_none() {
        Err(Error::other(
            "task interval must be positive and fit the monotonic clock",
        ))
    } else {
        Ok(())
    }
}
fn shutting_down(shutdown: &watch::Receiver<bool>) -> bool {
    *shutdown.borrow() || shutdown.has_changed().is_err()
}
fn daily_delay(now: SystemTime, seconds: u32) -> Duration {
    const DAY: u64 = 86_400;
    let elapsed = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let since_midnight = Duration::new(elapsed.as_secs() % DAY, elapsed.subsec_nanos());
    let target = Duration::from_secs(seconds.into());
    if target > since_midnight {
        target - since_midnight
    } else {
        target + Duration::from_secs(DAY) - since_midnight
    }
}

async fn run(
    guard: Running,
    state: Arc<BotState>,
    mut shutdown: watch::Receiver<bool>,
    mut control: watch::Receiver<Control>,
) {
    let task = &guard.0;
    let mut cancel = control.clone();
    tokio::select! {
        biased;
        _ = shutdown.wait_for(|stopped| *stopped) => {},
        _ = cancel.wait_for(|mode| *mode == Control::Cancel) => {},
        _ = run_iterations(task, &state, &mut control) => {},
    }
    task.progress.lock().unwrap().next = None;
    if let Some(after) = &task.after {
        if let Err(error) = after(state.clone()).await {
            report(task, &state, error).await;
        }
    }
}

async fn run_iterations(
    task: &Task,
    state: &Arc<BotState>,
    control: &mut watch::Receiver<Control>,
) {
    if let Some(before) = &task.before {
        if let Err(error) = before(state.clone()).await {
            report(task, state, error).await;
            return;
        }
    }
    let mut schedule = task.schedule.subscribe();
    let mut finished = None;
    let mut retry = None;
    let mut backoff = Duration::from_secs(1);
    while *control.borrow() == Control::Run {
        let selected = *schedule.borrow_and_update();
        let deadline = retry.or_else(|| match selected {
            Schedule::Interval(period) => finished.and_then(|at: Instant| at.checked_add(period)),
            Schedule::DailyUtc(seconds) => {
                Some(Instant::now() + daily_delay(SystemTime::now(), seconds))
            }
        });
        if let Some(deadline) = deadline {
            task.progress.lock().unwrap().next = Some(deadline);
            tokio::select! {
                biased;
                _ = control.wait_for(|mode| *mode != Control::Run) => break,
                _ = schedule.changed(), if retry.is_none() => continue,
                _ = tokio::time::sleep_until(deadline) => {},
            }
        }
        task.progress.lock().unwrap().next = None;
        let result = (task.callback)(state.clone()).await;
        {
            let mut progress = task.progress.lock().unwrap();
            progress.count = progress.count.saturating_add(1);
            progress.failed = result.is_err();
        }
        if let Err(error) = result {
            let predicates = task.predicates.lock().unwrap().clone();
            if predicates.iter().any(|predicate| predicate(&error)) {
                retry = Some(Instant::now() + backoff);
                backoff = (backoff * 2).min(Duration::from_secs(60));
                continue;
            }
            report(task, state, error).await;
        }
        retry = None;
        backoff = Duration::from_secs(1);
        finished = Some(Instant::now());
    }
}

async fn report(task: &Task, state: &Arc<BotState>, error: Error) {
    if let Some(handler) = &task.on_error {
        handler(state.clone(), error).await;
    } else {
        eprintln!("Background task '{}' failed: {error}", task.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn state() -> Arc<BotState> {
        Arc::new(BotState::new(
            crate::http::Http::new(Arc::new(serenity::http::Http::new("test"))),
            crate::cache::Cache::new(Arc::new(serenity::cache::Cache::new())),
            vec![],
        ))
    }

    #[tokio::test]
    async fn start_stop_restart_and_error_continuation() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_task = calls.clone();
        let task = TaskLoop::new(
            "test",
            Duration::from_millis(2),
            Arc::new(move |_| {
                let calls = calls_for_task.clone();
                Box::pin(async move {
                    let count = calls.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        Err(Error::other("first iteration"))
                    } else {
                        Ok(())
                    }
                })
            }),
        )
        .unwrap();
        assert!(!task.start().await);
        let (tx, rx) = watch::channel(false);
        task.ready(state(), rx.clone()).await;
        assert!(!task.start().await);
        tokio::time::sleep(Duration::from_millis(12)).await;
        assert!(calls.load(Ordering::SeqCst) >= 2);
        assert!(task.stop().await);
        assert!(!task.stop().await);
        assert!(task.start().await);
        assert!(task.stop().await);
        drop(tx);
        assert!(!task.start().await);
    }

    #[tokio::test]
    async fn ready_is_idempotent_and_manual_stop_stays_stopped() {
        let calls = Arc::new(AtomicUsize::new(0));
        let task = TaskLoop::new(
            "ready",
            Duration::from_millis(20),
            Arc::new({
                let calls = calls.clone();
                move |_| {
                    let calls = calls.clone();
                    Box::pin(async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    })
                }
            }),
        )
        .unwrap();
        let (_tx, rx) = watch::channel(false);
        task.ready(state(), rx.clone()).await;
        task.ready(state(), rx).await;
        tokio::time::sleep(Duration::from_millis(3)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(task.stop().await);
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn simultaneous_shard_ready_events_start_only_one_loop() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
        let task = TaskLoop::new(
            "multi-shard",
            Duration::from_secs(3600),
            Arc::new({
                let calls = calls.clone();
                move |_| {
                    let calls = calls.clone();
                    let events = events.clone();
                    Box::pin(async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        let _ = events.send(());
                        Ok(())
                    })
                }
            }),
        )
        .unwrap();
        let (_tx, rx) = watch::channel(false);
        let shared = state();
        tokio::join!(
            task.ready(shared.clone(), rx.clone()),
            task.ready(shared.clone(), rx.clone()),
            task.ready(shared.clone(), rx.clone()),
        );
        tokio::time::timeout(Duration::from_secs(1), received.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(task.stop().await);
        task.ready(shared, rx).await;
        assert!(!task.is_running());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn hooks_interval_change_error_and_cancel() {
        use tokio::sync::mpsc;
        let (events, mut received) = mpsc::unbounded_channel();
        let callback_events = events.clone();
        let mut task = TaskLoop::new(
            "hooks",
            Duration::from_secs(60),
            Arc::new(move |_| {
                let events = callback_events.clone();
                Box::pin(async move {
                    events.send("callback").unwrap();
                    Err(Error::other("demo"))
                })
            }),
        )
        .unwrap();
        let hook = |name| -> TaskCallback {
            let events = events.clone();
            Arc::new(move |_| {
                let events = events.clone();
                Box::pin(async move {
                    events.send(name).unwrap();
                    Ok(())
                })
            })
        };
        let error_events = events.clone();
        task.configure_hooks(
            Some(hook("before")),
            Some(hook("after")),
            Some(Arc::new(move |_, _| {
                let events = error_events.clone();
                Box::pin(async move {
                    events.send("error").unwrap();
                })
            })),
        );
        let (_shutdown, rx) = watch::channel(false);
        task.ready(state(), rx).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            for expected in ["before", "callback", "error"] {
                assert_eq!(received.recv().await, Some(expected));
            }
            assert!(task.is_running() && task.failed());
            assert_eq!(task.count(), 1);
            task.change_interval(Duration::from_millis(10)).unwrap();
            assert_eq!(received.recv().await, Some("callback"));
            assert_eq!(received.recv().await, Some("error"));
            assert!(task.cancel().await);
            assert_eq!(received.recv().await, Some("after"));
            assert!(!task.is_running());
            assert!(task.next_iteration().is_none());
        })
        .await
        .unwrap();
    }

    #[test]
    fn daily_delay_rolls_to_tomorrow() {
        let seven = 7 * 3600;
        assert_eq!(
            daily_delay(UNIX_EPOCH, seven),
            Duration::from_secs(seven.into())
        );
        assert_eq!(
            daily_delay(UNIX_EPOCH + Duration::from_secs(seven.into()), seven),
            Duration::from_secs(86_400)
        );
    }

    #[test]
    fn zero_duration_is_rejected() {
        let result = TaskLoop::new(
            "zero",
            Duration::ZERO,
            Arc::new(|_| Box::pin(async { Ok(()) })),
        );
        assert!(result.is_err());
    }
}
