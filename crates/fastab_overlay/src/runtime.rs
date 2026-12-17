//! The main thread's state and tasks.
//!
//! [`App`] is borrowed mutably for one piece of work at a time: an event, a
//! task's step, a click. What that work changed is drawn when it ends, never in
//! the middle of it. Tasks are futures the main dispatch queue polls.
//!
//! Nothing awaited here may be a tokio resource. The UI loop runs outside
//! `block_on`, and a tokio primitive polled from it draws on a budget nobody
//! refills (see the project guide).

use std::cell::{Ref, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::task::{Context as PollContext, Poll, Waker};
use std::time::Duration;

use async_task::Runnable;

use crate::popup::{Popup, redraw_changed};

pub struct App {
    this: Weak<RefCell<App>>,
    executor: Executor,
    last_popup: u64,
    /// Goes up with every change, so that what was drawn can be told from what
    /// has changed since.
    changes: u64,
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
                last_popup: 0,
                changes: 0,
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

    /// Has the popup drawn again, once this piece of work is done.
    pub fn notify(&mut self) {
        self.changes += 1;
    }

    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    pub(crate) fn next_popup(&mut self) -> u64 {
        self.last_popup += 1;
        self.last_popup
    }

    /// Runs `task` on this thread. Dropping the returned [`Task`] cancels it.
    pub fn spawn<F, R>(&self, task: F) -> Task<R>
    where
        F: AsyncFnOnce(&mut AsyncApp) -> R + 'static,
        R: 'static,
    {
        let mut app = AsyncApp {
            app: self.this.clone(),
            executor: self.executor.clone(),
        };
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
}

pub(crate) fn enter<R>(app: &RefCell<App>, work: impl FnOnce(&mut App) -> R) -> R {
    let mut app = app.borrow_mut();
    let result = work(&mut app);
    redraw_changed(&mut app);
    result
}

/// Like [`enter`], for callbacks AppKit may deliver while `App` is in use.
#[cfg(target_os = "macos")]
pub(crate) fn try_enter(app: &RefCell<App>, work: impl FnOnce(&mut App)) -> bool {
    let Ok(mut app) = app.try_borrow_mut() else {
        return false;
    };
    work(&mut app);
    redraw_changed(&mut app);
    true
}

/// A value several owners on the main thread share. Reading and updating take
/// the [`App`], so the compiler refuses an update while something reads.
pub struct Entity<T>(Rc<RefCell<T>>);

impl<T> Clone for Entity<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Entity<T> {
    pub fn new(value: T) -> Self {
        Self(Rc::new(RefCell::new(value)))
    }

    /// For a value that keeps a handle on itself.
    pub fn new_cyclic(build: impl FnOnce(WeakEntity<T>) -> T) -> Self {
        Self(Rc::new_cyclic(|this| RefCell::new(build(WeakEntity(this.clone())))))
    }

    pub fn read<'a>(&'a self, _app: &'a App) -> Ref<'a, T> {
        self.0.borrow()
    }

    pub fn update<R>(&self, app: &mut App, work: impl FnOnce(&mut T, &mut App) -> R) -> R {
        work(&mut self.0.borrow_mut(), app)
    }

    pub fn downgrade(&self) -> WeakEntity<T> {
        WeakEntity(Rc::downgrade(&self.0))
    }
}

pub struct WeakEntity<T>(Weak<RefCell<T>>);

impl<T> Clone for WeakEntity<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Default for WeakEntity<T> {
    fn default() -> Self {
        Self(Weak::new())
    }
}

impl<T> WeakEntity<T> {
    pub fn upgrade(&self) -> Option<Entity<T>> {
        self.0.upgrade().map(Entity)
    }

    /// `None` once the entity is gone.
    pub fn update<R>(&self, app: &AsyncApp, work: impl FnOnce(&mut T, &mut App) -> R) -> Option<R> {
        let entity = self.upgrade()?;
        let app = app.app.upgrade()?;
        Some(enter(&app, |app| entity.update(app, work)))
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
            objc2::rc::autoreleasepool(|_| {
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
    use std::collections::VecDeque;

    use super::{App, Arc, Dispatch, Duration, Executor, Mutex, Rc, RefCell, Runnable, enter};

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
    use std::rc::Rc;
    use std::time::Duration;

    use super::{Entity, TestApp};

    #[test]
    fn every_change_counts_and_reads_see_the_last() {
        let cx = &mut TestApp::default();
        let value = Entity::new(1);
        cx.update(|cx| {
            let before = cx.changes();
            for next in [2, 3] {
                value.update(cx, |value, cx| {
                    *value = next;
                    cx.notify();
                });
            }
            assert_eq!(cx.changes(), before + 2);
            assert_eq!(*value.read(cx), 3);
        });
    }

    #[test]
    fn a_task_does_not_keep_the_entity_it_works_on() {
        let cx = &mut TestApp::default();
        let value = Entity::new(0);
        let weak = value.downgrade();
        let ran = Rc::new(std::cell::Cell::new(0));
        for _ in 0..2 {
            let (weak, ran) = (weak.clone(), ran.clone());
            cx.update(|cx| {
                cx.spawn(async move |cx| {
                    cx.executor().timer(Duration::from_millis(10)).await;
                    if weak.update(cx, |value, _| *value += 1).is_some() {
                        ran.set(ran.get() + 1);
                    }
                })
                .detach();
            });
            cx.run_until_parked();
        }
        cx.advance_clock(Duration::from_millis(10));
        assert_eq!(ran.get(), 2);
        cx.update(|cx| assert_eq!(*value.read(cx), 2));
        drop(value);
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
