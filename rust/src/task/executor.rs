//! The main-thread executor: a run queue owned by a Zenject container, which
//! empties it once per frame.

use std::{
    cell::RefCell,
    future::Future,
    mem,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use async_task::{FallibleTask, Runnable};
use libil2cpp::{Il2CppObject, unsafe_impl_reference_type};

use super::player_loop;
use crate::{
    Error, Result,
    lapiz_raw as raw,
    zenject::DiContainer,
};

/// Runs futures on the Unity main thread, for as long as the Zenject container
/// it was installed into lives.
///
/// This is a handle: clones share one executor, and any thread may use them.
/// Get one from [`install`](Self::install), from [`resolve`](Self::resolve), or
/// by injecting a [`MainThreadExecutor`] into an affinity hook.
/// 
/// Note that while technically this only runs if the installed container is alive, in practice the container lives as long as the game, so this executor does too.
/// Except in a soft shutdown, where the container is disposed and the executor stops running tasks. In that case, any tasks that are still running will be cancelled.
/// 
/// TODO: make a global executor that runs tasks outside of Zenject containers, so that tasks can run even after the container is disposed. This would be useful for tasks that need to finish even during a soft shutdown, such as saving data or cleaning up resources.
#[derive(Debug, Clone)]
pub struct UnityExecutor(Arc<Queue>);

impl UnityExecutor {
    /// Binds an executor into `container`. Call this from a
    /// [`Zenjector::install`](crate::Zenjector::install) callback.
    ///
    /// If this mod already has one in `container` or a parent of it, that one
    /// is returned instead.
    ///
    /// When the container is disposed, unfinished tasks are cancelled: at once
    /// if they are ready to run, otherwise when they next wake.
    pub fn install(container: &mut DiContainer) -> Result<Self> {
        if let Some(existing) = Self::resolve(container)? {
            return Ok(existing);
        }
        let executor = Self(Arc::default());
        raw::safe::executor_install(container.into(), executor.clone().into_raw())?;
        // TODO: Make this handled by lapiz
        player_loop::install();
        Ok(executor)
    }

    /// This mod's executor in `container` or its closest parent that has one.
    pub fn resolve(container: &mut DiContainer) -> Result<Option<Self>> {
        let object = raw::safe::executor_resolve(container.into())?;
        Ok(object.map(|object| object.executor()))
    }

    /// Starts `future` on the main thread. It is first polled on the next frame.
    ///
    /// A panic inside the future aborts the game.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        JoinHandle(Some(self.start(future)))
    }

    /// Runs `future` on the main thread and returns its output to the caller,
    /// which may be on any runtime. Fails if the container is disposed first.
    ///
    /// Unlike with [`spawn`](Self::spawn), dropping the returned future cancels
    /// the work.
    pub async fn run<F>(&self, future: F) -> Result<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.start(future).await.ok_or_else(cancelled)
    }
}

/// The il2cpp object that an [`UnityExecutor`] is bound as. Inject it to use the
/// executor in an affinity hook:
///
/// ```no_run
/// # use lapiz_rs::libil2cpp::{Il2CppObject, unsafe_impl_reference_type};
/// # #[repr(C)]
/// # pub struct PauseController { object: Il2CppObject }
/// # unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for PauseController.object => PauseController);
/// use lapiz_rs::{affinity_hook, task::MainThreadExecutor};
///
/// #[affinity_hook("", "PauseController", "Pause")]
/// #[inject(MainThreadExecutor)]
/// fn pause(this: &mut PauseController) {
///     pause.injected().executor().spawn(async { /* ... */ });
///     pause.original(this)
/// }
/// # fn main() {}
/// ```
#[repr(C)]
#[derive(Debug)]
pub struct MainThreadExecutor {
    object: Il2CppObject,
}

impl MainThreadExecutor {
    /// The executor, which can outlive this object and move between threads.
    pub fn executor(&self) -> UnityExecutor {
        let queue = raw::safe::executor_queue(self.into()).as_ptr();
        // SAFETY: only `UnityExecutor::into_raw` makes these objects, and they own
        // their queue until they are collected.
        unsafe {
            Arc::increment_strong_count(queue);
            UnityExecutor(Arc::from_raw(queue))
        }
    }
}

/// A task started by [`UnityExecutor::spawn`]. Await it, from any runtime, for its
/// output. Fails if the executor's container is disposed first.
///
/// Dropping the handle detaches the task, which keeps running. Use
/// [`cancel`](Self::cancel) to stop it.
#[derive(Debug)]
pub struct JoinHandle<T>(Option<FallibleTask<T>>);

impl<T> JoinHandle<T> {
    /// Stops the task. The main thread drops its future on the next frame.
    pub fn cancel(mut self) {
        drop(self.0.take());
    }

    /// Whether the task has finished or was cancelled.
    pub fn is_finished(&self) -> bool {
        self.0.as_ref().is_none_or(FallibleTask::is_finished)
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // Only `cancel` and `drop` empty the handle, and both consume it.
        let task = self.0.as_mut().expect("JoinHandle polled after it was consumed");
        Pin::new(task).poll(cx).map(|output| output.ok_or_else(cancelled))
    }
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.detach();
        }
    }
}

// The class name differs in each mod, so ask the shim for the class.
unsafe_impl_reference_type!(in ::libil2cpp for MainThreadExecutor.object => LapizRs.MainThreadExecutor {
    raw::safe::executor_class().unwrap_or_else(|e| panic!("LapizRs.MainThreadExecutor: {e}"))
});

impl UnityExecutor {
    /// Makes a task and queues it for its first poll. `async_task` calls the closure
    /// again on each wake, which is how a waiting task gets back in the queue.
    fn start<F>(&self, future: F) -> FallibleTask<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let queue = Arc::clone(&self.0);
        let (runnable, task) = async_task::spawn(future, move |runnable| queue.push(runnable));
        runnable.schedule();
        task.fallible()
    }

    /// Hands this executor to the shim, which ticks, closes and drops it.
    fn into_raw(self) -> raw::LapizExecutor {
        // SAFETY, for all three: the shim passes the pointer from
        // `Arc::into_raw`, and calls `drop_queue` once, last.
        // Once per frame: polls the tasks that are ready.
        unsafe extern "C" fn tick(queue: *const Queue) {
            player_loop::check();
            unsafe { &*queue }.run();
        }
        // When the container is disposed: cancels the tasks.
        unsafe extern "C" fn close(queue: *const Queue) {
            unsafe { &*queue }.close();
        }
        // When the GC collects the C# object: gives up its share of the queue.
        unsafe extern "C" fn drop_queue(queue: *const Queue) {
            drop(unsafe { Arc::from_raw(queue) });
        }
        raw::LapizExecutor {
            tick: Some(tick),
            close: Some(close),
            user_data: Arc::into_raw(self.0),
            drop: Some(drop_queue),
        }
    }
}

thread_local! {
    /// While [`run_woken`] wakes tasks, the ones it woke. `Queue::push` runs
    /// inside `Waker::wake`, which cannot pass this as an argument.
    static WOKEN: RefCell<Option<Vec<Runnable>>> = const { RefCell::new(None) };
}

/// Calls `wake`, then polls the executor tasks that it woke, instead of leaving
/// them for the next frame. Only call this on the main thread.
pub(super) fn run_woken(wake: impl FnOnce()) {
    WOKEN.set(Some(Vec::new()));
    wake();
    for runnable in WOKEN.take().into_iter().flatten() {
        runnable.run();
    }
}

/// Tasks to poll on the next frame, or `None` once closed.
#[derive(Debug)]
pub struct Queue(Mutex<Option<Vec<Runnable>>>);

impl Queue {
    /// Queues a task to be polled. Runs inside `Waker::wake`, on any thread, so the
    /// task itself does not continue here but in [`run`](Self::run).
    fn push(&self, runnable: Runnable) {
        let rejected = match &mut *self.0.lock().unwrap() {
            Some(ready) => {
                WOKEN.with_borrow_mut(|woken| woken.as_mut().unwrap_or(ready).push(runnable));
                None
            }
            None => Some(runnable),
        };
        // Dropping a runnable cancels its task, which can wake other tasks and
        // so lock the queue again.
        drop(rejected);
    }

    /// Polls every task that was ready when the frame began. Tasks woken
    /// meanwhile wait for the next frame, so a task that wakes itself cannot
    /// stall the game.
    fn run(&self) {
        let ready = self.0.lock().unwrap().as_mut().map(mem::take);
        for runnable in ready.into_iter().flatten() {
            runnable.run();
        }
    }

    /// Cancels the ready tasks. The others are cancelled when they next wake.
    fn close(&self) {
        let ready = self.0.lock().unwrap().take();
        drop(ready);
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self(Mutex::new(Some(Vec::new())))
    }
}

fn cancelled() -> Error {
    Error::new("the main-thread executor's container was disposed")
}

#[cfg(test)]
mod tests {
    use std::{
        future::{Future, pending},
        pin::pin,
        task::{Context, Poll, Waker},
    };

    use super::UnityExecutor;
    use crate::coroutine::yield_now;

    impl UnityExecutor {
        pub(crate) fn for_test() -> Self {
            Self(Default::default())
        }

        pub(crate) fn run_frame(&self) {
            self.0.run();
        }

        /// Runs frames until `future`, which is polled here, finishes.
        pub(crate) fn run_until<F: Future>(&self, future: F) -> F::Output {
            let mut future = pin!(future);
            let mut cx = Context::from_waker(Waker::noop());
            loop {
                if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
                    return output;
                }
                self.0.run();
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn spawned_task_resumes_on_the_next_frame() {
        let executor = UnityExecutor::for_test();
        let handle = executor.spawn(yield_now());
        executor.0.run();
        assert!(!handle.is_finished());
        executor.0.run();
        assert!(handle.is_finished());
    }

    #[test]
    fn run_returns_the_output() {
        let executor = UnityExecutor::for_test();
        assert_eq!(executor.run_until(executor.run(async { 42 })), Ok(42));
    }

    #[test]
    fn closing_cancels_ready_and_new_tasks() {
        let executor = UnityExecutor::for_test();
        let ready = executor.spawn(pending::<()>());
        executor.0.close();
        let new = executor.spawn(async {});
        assert!(executor.run_until(ready).is_err());
        assert!(executor.run_until(new).is_err());
    }
}
