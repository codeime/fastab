//! The main thread's state and tasks.
//!
//! [`App`] owns every [`Entity`] on the main thread and is borrowed mutably for
//! one piece of work at a time: an event, a task's step, a click. What that work
//! notified is delivered when it ends, never in the middle of it. Tasks are
//! futures the main dispatch queue polls.
//!
//! Nothing awaited here may be a tokio resource. The UI loop runs outside
//! `block_on`, and a tokio primitive polled from it draws on a budget nobody
//! refills (see the project guide).

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::future::Future;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::task::{Context as PollContext, Poll, Waker};
use std::time::Duration;

use async_task::Runnable;

use crate::popup::Popup;

type Observer = Box<dyn FnMut(&mut App)>;

pub struct App {
    this: Weak<RefCell<App>>,
    executor: Executor,
    entities: HashMap<u64, Box<dyn Any>>,
    observers: HashMap<u64, Vec<(u64, Observer)>>,
    next_id: u64,
    notified: VecDeque<u64>,
    /// Goes up with every notification, so that what was drawn can be told from
    /// what has changed since.
    notifications: u64,
    /// Entities whose last handle is gone, and subscriptions that ended. Both
    /// can happen anywhere, so they are collected here and settled in `flush`.
    dropped: Rc<RefCell<Vec<u64>>>,
    cancelled: Rc<RefCell<Vec<u64>>>,
    pub(crate) popups: Vec<Popup>,
    pub(crate) popup_closed: Option<Rc<dyn Fn()>>,
    /// False in tests, which have no window server to talk to.
    pub(crate) can_open_windows: bool,
}

impl App {
    fn create(executor: Executor, can_open_windows: bool) -> Rc<RefCell<Self>> {
        Rc::new_cyclic(|this| {
            RefCell::new(Self {
                this: this.clone(),
                executor,
                entities: HashMap::new(),
                observers: HashMap::new(),
                next_id: 0,
                notified: VecDeque::new(),
                notifications: 0,
                dropped: Rc::default(),
                cancelled: Rc::default(),
                popups: Vec::new(),
                popup_closed: None,
                can_open_windows,
            })
        })
    }

    /// The application's own instance, driven by the main dispatch queue.
    #[cfg(target_os = "macos")]
    pub(crate) fn on_main_queue() -> Rc<RefCell<Self>> {
        Self::create(Executor(Arc::new(MainQueue)), true)
    }

    pub(crate) fn notifications(&self) -> u64 {
        self.notifications
    }

    pub(crate) fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// A value the app owns, and a first handle on it.
    #[allow(clippy::new_ret_no_self)]
    pub fn new<T: 'static>(&mut self, build: impl FnOnce(&mut Context<'_, T>) -> T) -> Entity<T> {
        let id = self.next_id();
        let entity = Entity {
            live: Rc::new(Live {
                id,
                dropped: self.dropped.clone(),
            }),
            value: PhantomData,
        };
        let value = build(&mut Context {
            entity: entity.downgrade(),
            app: self,
        });
        self.entities.insert(id, Box::new(value));
        entity
    }

    /// Calls `observer` after each piece of work that notified `entity`, until
    /// the subscription is dropped.
    pub fn observe<T: 'static>(
        &mut self,
        entity: &Entity<T>,
        mut observer: impl FnMut(Entity<T>, &mut App) + 'static,
    ) -> Subscription {
        let subscription = Subscription {
            id: self.next_id(),
            cancelled: self.cancelled.clone(),
        };
        let observed = entity.downgrade();
        self.observers.entry(entity.live.id).or_default().push((
            subscription.id,
            Box::new(move |app: &mut App| {
                if let Some(entity) = observed.upgrade() {
                    observer(entity, app);
                }
            }),
        ));
        subscription
    }

    /// Runs `task` on this thread. Dropping the returned [`Task`] cancels it.
    pub fn spawn<F, R>(&self, task: F) -> Task<R>
    where
        F: AsyncFnOnce(&mut AsyncApp) -> R + 'static,
        R: 'static,
    {
        let mut app = self.to_async();
        self.executor.spawn(async move { task(&mut app).await })
    }

    pub fn executor(&self) -> &Executor {
        &self.executor
    }

    /// Windows that exist, shown or not.
    pub fn window_count(&self) -> usize {
        self.popups.len()
    }

    /// `callback` runs each time the last window has been destroyed.
    pub fn on_windows_closed(&mut self, callback: impl Fn() + 'static) {
        self.popup_closed = Some(Rc::new(callback));
    }

    /// Ends the process once the current work is done.
    pub fn quit(&self) {
        #[cfg(target_os = "macos")]
        if self.can_open_windows {
            crate::application::terminate();
        }
    }

    fn to_async(&self) -> AsyncApp {
        AsyncApp {
            app: self.this.clone(),
            executor: self.executor.clone(),
        }
    }

    fn flush(&mut self) {
        loop {
            let cancelled = std::mem::take(&mut *self.cancelled.borrow_mut());
            if !cancelled.is_empty() {
                self.observers.retain(|_, observers| {
                    observers.retain(|(id, _)| !cancelled.contains(id));
                    !observers.is_empty()
                });
            }
            if let Some(id) = self.notified.pop_front() {
                // Taken out while they run: an observer gets the whole `App`.
                let Some(mut observers) = self.observers.remove(&id) else {
                    continue;
                };
                for (subscription, observer) in &mut observers {
                    // One before it may have ended this one.
                    if !self.cancelled.borrow().contains(subscription) {
                        observer(self);
                    }
                }
                observers.append(self.observers.entry(id).or_default());
                self.observers.insert(id, observers);
                continue;
            }
            let dropped = std::mem::take(&mut *self.dropped.borrow_mut());
            if dropped.is_empty() {
                return;
            }
            for id in dropped {
                self.observers.remove(&id);
                // A value can hold the last handle of another entity.
                self.entities.remove(&id);
            }
        }
    }
}

pub(crate) fn enter<R>(app: &RefCell<App>, work: impl FnOnce(&mut App) -> R) -> R {
    let mut app = app.borrow_mut();
    let result = work(&mut app);
    app.flush();
    result
}

/// Like [`enter`], for callbacks AppKit may deliver while `App` is in use.
#[cfg(target_os = "macos")]
pub(crate) fn try_enter(app: &RefCell<App>, work: impl FnOnce(&mut App)) -> bool {
    let Ok(mut app) = app.try_borrow_mut() else {
        return false;
    };
    work(&mut app);
    app.flush();
    true
}

struct Live {
    id: u64,
    dropped: Rc<RefCell<Vec<u64>>>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.dropped.borrow_mut().push(self.id);
    }
}

/// A shared handle on a value that [`App`] owns.
pub struct Entity<T> {
    live: Rc<Live>,
    value: PhantomData<fn() -> T>,
}

impl<T> Clone for Entity<T> {
    fn clone(&self) -> Self {
        Self {
            live: self.live.clone(),
            value: PhantomData,
        }
    }
}

impl<T: 'static> Entity<T> {
    pub fn read<'a>(&self, app: &'a App) -> &'a T {
        app.entities
            .get(&self.live.id)
            .and_then(|value| value.downcast_ref())
            .expect("an entity is not read while it is being updated")
    }

    pub fn update<R>(&self, app: &mut App, work: impl FnOnce(&mut T, &mut Context<'_, T>) -> R) -> R {
        let id = self.live.id;
        let mut value = app
            .entities
            .remove(&id)
            .expect("an entity is not updated while it is being updated");
        let result = work(
            value.downcast_mut().expect("an entity keeps its type"),
            &mut Context {
                entity: self.downgrade(),
                app,
            },
        );
        app.entities.insert(id, value);
        result
    }

    pub fn downgrade(&self) -> WeakEntity<T> {
        WeakEntity {
            live: Rc::downgrade(&self.live),
            value: PhantomData,
        }
    }
}

pub struct WeakEntity<T> {
    live: Weak<Live>,
    value: PhantomData<fn() -> T>,
}

impl<T> Clone for WeakEntity<T> {
    fn clone(&self) -> Self {
        Self {
            live: self.live.clone(),
            value: PhantomData,
        }
    }
}

impl<T: 'static> WeakEntity<T> {
    pub fn upgrade(&self) -> Option<Entity<T>> {
        Some(Entity {
            live: self.live.upgrade()?,
            value: PhantomData,
        })
    }

    /// `None` once the entity is gone.
    pub fn update<R>(&self, app: &AsyncApp, work: impl FnOnce(&mut T, &mut Context<'_, T>) -> R) -> Option<R> {
        let app = app.app.upgrade()?;
        enter(&app, |app| Some(self.upgrade()?.update(app, work)))
    }
}

/// [`App`], for work on one entity.
pub struct Context<'a, T> {
    app: &'a mut App,
    entity: WeakEntity<T>,
}

impl<T: 'static> Context<'_, T> {
    /// Tells the entity's observers, once this piece of work is done.
    pub fn notify(&mut self) {
        let Some(live) = self.entity.live.upgrade() else {
            return;
        };
        self.app.notifications += 1;
        if !self.app.notified.contains(&live.id) {
            self.app.notified.push_back(live.id);
        }
    }

    pub fn spawn<F, R>(&self, task: F) -> Task<R>
    where
        F: AsyncFnOnce(WeakEntity<T>, &mut AsyncApp) -> R + 'static,
        R: 'static,
    {
        let entity = self.entity.clone();
        self.app.spawn(async move |app: &mut AsyncApp| task(entity, app).await)
    }
}

impl<T> Deref for Context<'_, T> {
    type Target = App;

    fn deref(&self) -> &App {
        self.app
    }
}

impl<T> DerefMut for Context<'_, T> {
    fn deref_mut(&mut self) -> &mut App {
        self.app
    }
}

/// What a task holds between its steps.
pub struct AsyncApp {
    app: Weak<RefCell<App>>,
    executor: Executor,
}

impl AsyncApp {
    pub fn update<R>(&self, work: impl FnOnce(&mut App) -> R) -> R {
        let app = self.app.upgrade().expect("the application outlives its tasks");
        enter(&app, work)
    }

    pub fn executor(&self) -> &Executor {
        &self.executor
    }
}

/// Ends an observation when dropped.
pub struct Subscription {
    id: u64,
    cancelled: Rc<RefCell<Vec<u64>>>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.cancelled.borrow_mut().push(self.id);
    }
}

/// A running task, cancelled when this is dropped.
pub struct Task<R>(async_task::Task<R>);

impl<R> Task<R> {
    pub fn detach(self) {
        self.0.detach();
    }
}

impl<R> Future for Task<R> {
    type Output = R;

    fn poll(mut self: Pin<&mut Self>, cx: &mut PollContext<'_>) -> Poll<R> {
        Pin::new(&mut self.0).poll(cx)
    }
}

trait Dispatch: Send + Sync {
    fn run(&self, task: Runnable);
    fn run_after(&self, delay: Duration, work: Box<dyn FnOnce() + Send>);
}

#[derive(Clone)]
pub struct Executor(Arc<dyn Dispatch>);

impl Executor {
    fn spawn<R: 'static>(&self, future: impl Future<Output = R> + 'static) -> Task<R> {
        let queue = self.0.clone();
        let (runnable, task) = async_task::spawn_local(future, move |runnable| queue.run(runnable));
        runnable.schedule();
        Task(task)
    }

    pub fn timer(&self, delay: Duration) -> Timer {
        let state = Arc::new(Mutex::new(TimerState::default()));
        let fired = state.clone();
        self.0.run_after(
            delay,
            Box::new(move || {
                let waker = {
                    let mut state = fired.lock().unwrap_or_else(|err| err.into_inner());
                    state.fired = true;
                    state.waker.take()
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            }),
        );
        Timer(state)
    }
}

#[derive(Default)]
struct TimerState {
    fired: bool,
    waker: Option<Waker>,
}

/// Ready once its delay has passed.
pub struct Timer(Arc<Mutex<TimerState>>);

impl Future for Timer {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut PollContext<'_>) -> Poll<()> {
        let mut state = self.0.lock().unwrap_or_else(|err| err.into_inner());
        if state.fired {
            return Poll::Ready(());
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

#[cfg(target_os = "macos")]
struct MainQueue;

#[cfg(target_os = "macos")]
impl Dispatch for MainQueue {
    fn run(&self, task: Runnable) {
        // AppKit drains its own pool per event, and a block is not one: what it
        // autoreleases would stay until the user next touched the app.
        dispatch::Queue::main().exec_async(move || {
            objc::rc::autoreleasepool(|| {
                task.run();
            });
        });
    }

    fn run_after(&self, delay: Duration, work: Box<dyn FnOnce() + Send>) {
        dispatch::Queue::main().exec_after(delay, work);
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use testing::TestApp;

#[cfg(any(test, feature = "test-support"))]
mod testing {
    use super::{App, Arc, Dispatch, Duration, Executor, Mutex, Rc, RefCell, Runnable, VecDeque, enter};

    type Work = Box<dyn FnOnce() + Send>;

    #[derive(Default)]
    struct State {
        ready: VecDeque<Runnable>,
        now: Duration,
        /// In the order they were asked for; ties fire in that order too.
        timers: Vec<(Duration, Work)>,
    }

    #[derive(Default)]
    struct TestQueue(Mutex<State>);

    impl TestQueue {
        fn state(&self) -> std::sync::MutexGuard<'_, State> {
            self.0.lock().unwrap_or_else(|err| err.into_inner())
        }

        fn take_due(&self, until: Duration) -> Option<Work> {
            let mut state = self.state();
            let (index, due) = state
                .timers
                .iter()
                .enumerate()
                .map(|(index, (due, _))| (index, *due))
                .min_by_key(|(_, due)| *due)?;
            if due > until {
                return None;
            }
            state.now = state.now.max(due);
            Some(state.timers.remove(index).1)
        }
    }

    impl Dispatch for TestQueue {
        fn run(&self, task: Runnable) {
            self.state().ready.push_back(task);
        }

        fn run_after(&self, delay: Duration, work: Work) {
            let mut state = self.state();
            let due = state.now + delay;
            state.timers.push((due, work));
        }
    }

    /// An [`App`] with a clock of its own and no windows.
    pub struct TestApp {
        app: Rc<RefCell<App>>,
        queue: Arc<TestQueue>,
    }

    impl Default for TestApp {
        fn default() -> Self {
            let queue = Arc::new(TestQueue::default());
            Self {
                app: App::create(Executor(queue.clone()), false),
                queue,
            }
        }
    }

    impl TestApp {
        pub fn update<R>(&self, work: impl FnOnce(&mut App) -> R) -> R {
            enter(&self.app, work)
        }

        pub fn run_until_parked(&self) {
            loop {
                while let Some(task) = {
                    let mut state = self.queue.state();
                    state.ready.pop_front()
                } {
                    task.run();
                }
                let now = self.queue.state().now;
                let Some(work) = self.queue.take_due(now) else {
                    return;
                };
                work();
            }
        }

        /// Moves the clock, running what comes due on the way in its order.
        pub fn advance_clock(&self, by: Duration) {
            let until = self.queue.state().now + by;
            self.run_until_parked();
            while let Some(work) = self.queue.take_due(until) {
                work();
                self.run_until_parked();
            }
            self.queue.state().now = until;
        }
    }

    impl Drop for TestApp {
        fn drop(&mut self) {
            // A task holds the queue it waits in.
            let state = std::mem::take(&mut *self.queue.state());
            drop(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use super::TestApp;

    #[test]
    fn observers_hear_of_a_change_once_and_only_after_the_work_that_made_it() {
        let cx = &mut TestApp::default();
        let heard = Rc::new(Cell::new(0));
        let (value, subscription) = cx.update(|cx| {
            let value = cx.new(|_| 1);
            let count = heard.clone();
            let subscription = cx.observe(&value, move |value, cx| {
                assert_eq!(*value.read(cx), 3);
                count.set(count.get() + 1);
            });
            (value, subscription)
        });
        cx.update(|cx| {
            for next in [2, 3] {
                value.update(cx, |value, cx| {
                    *value = next;
                    cx.notify();
                });
            }
            assert_eq!(heard.get(), 0);
        });
        assert_eq!(heard.get(), 1);
        drop(subscription);
        cx.update(|cx| value.update(cx, |_, cx| cx.notify()));
        assert_eq!(heard.get(), 1);
    }

    #[test]
    fn the_last_handle_frees_an_entity_and_what_it_held() {
        let cx = &mut TestApp::default();
        let (outer, inner) = cx.update(|cx| {
            let inner = cx.new(|_| Rc::new(()));
            let value = Rc::downgrade(inner.read(cx));
            (cx.new(|_| inner), value)
        });
        let weak = outer.downgrade();
        assert!(inner.upgrade().is_some());
        drop(outer);
        cx.update(|_| ());
        assert!(inner.upgrade().is_none());
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn timers_fire_in_order_and_a_dropped_task_never_wakes() {
        let cx = &mut TestApp::default();
        let order = Rc::new(std::cell::RefCell::new(Vec::new()));
        let cancelled = cx.update(|cx| {
            let mut tasks = Vec::new();
            for delay in [30, 10, 20] {
                let order = order.clone();
                tasks.push(cx.spawn(async move |cx| {
                    cx.executor().timer(Duration::from_millis(delay)).await;
                    order.borrow_mut().push(delay);
                }));
            }
            let cancelled = tasks.pop();
            tasks.into_iter().for_each(super::Task::detach);
            cancelled
        });
        drop(cancelled);
        cx.advance_clock(Duration::from_millis(15));
        assert_eq!(*order.borrow(), [10]);
        cx.advance_clock(Duration::from_millis(15));
        assert_eq!(*order.borrow(), [10, 30]);
    }
}
