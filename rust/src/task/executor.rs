//! The main-thread executors: run queues that are emptied once per frame.
//!
//! The queues are in `liblapiz.so`. Lapiz sees each task only as a
//! [`raw::LapizRunnable`], so mods need not agree on a Rust version.

use std::{
    ffi::c_void,
    future::Future,
    pin::Pin,
    ptr::NonNull,
    sync::Arc,
    task::{Context, Poll},
};

use async_task::{FallibleTask, Runnable};
use libil2cpp::{Il2CppObject, unsafe_impl_reference_type};

use crate::{
    Error, ModInfo, Result,
    lapiz_raw as raw,
    zenject::DiContainer,
};

/// The global main-thread executor, like C#'s UniTask. Unity's player loop runs it, for
/// all mods, until the game exits.
///
/// Its tasks belong to no Zenject container, so they also survive a soft restart: use it
/// to finish saving, for example. A task that uses the objects of a container should end
/// with it, so run that on a [`MainThreadScopedExecutor`].
///
/// This is the il2cpp class. Use [`get`](Self::get), or inject it into an affinity hook:
///
/// ```no_run
/// use lapiz_rs::{affinity_hook, bs_cordl::GlobalNamespace::PauseController, task::UnityMainThreadExecutor};
///
/// #[affinity_hook(PauseController::Pause)]
/// #[inject(UnityMainThreadExecutor)]
/// fn pause(this: &mut PauseController) {
///     pause.injected().executor().spawn(async { /* ... */ });
///     pause.original(this)
/// }
/// # fn main() {}
/// ```
#[repr(C)]
#[derive(Debug)]
pub struct UnityMainThreadExecutor {
    object: Il2CppObject,
}

impl UnityMainThreadExecutor {
    /// The executor, from any thread. Tasks that you start before the game has its App
    /// container wait for that.
    ///
    /// Fails if Lapiz could not add its step to the player loop.
    pub fn get() -> Result<UnityExecutor> {
        raw::safe::unity_main_thread_executor().map(UnityExecutor::new)
    }

    /// The same, from an injected object.
    ///
    /// # Panics
    /// If [`get`](Self::get) fails.
    pub fn executor(&self) -> UnityExecutor {
        Self::get().expect("the player loop has no step for the main-thread executor")
    }
}

/// A mod's own main-thread executor in one Zenject container, which ticks it.
///
/// When the container is disposed, unfinished tasks are cancelled: at once if they are
/// ready to run, otherwise when they next wake.
#[derive(Debug)]
pub enum MainThreadScopedExecutor {}

impl MainThreadScopedExecutor {
    /// This mod's executor in exactly this container. The first call binds it, so make
    /// that from a [`Zenjector::install`](crate::Zenjector::install) callback.
    pub fn get(container: &mut DiContainer, mod_info: &ModInfo) -> Result<UnityExecutor> {
        raw::safe::main_thread_scoped_executor(container.into(), &mod_info.id).map(UnityExecutor::new)
    }
}

/// Runs futures on the Unity main thread. A handle to the [`UnityMainThreadExecutor`] or
/// a [`MainThreadScopedExecutor`], which any thread may use and clone.
#[derive(Debug, Clone)]
pub struct UnityExecutor(Arc<Queue>);

impl UnityExecutor {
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
    /// which may be on any runtime. Fails if a scoped executor's container is
    /// disposed first.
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

/// A task started by [`UnityExecutor::spawn`]. Await it, from any runtime, for its
/// output. Fails if a scoped executor's container is disposed first.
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

unsafe_impl_reference_type!(in ::libil2cpp for UnityMainThreadExecutor.object => Lapiz.Utilities.UnityMainThreadExecutor {
    raw::safe::unity_main_thread_executor_class().unwrap_or_else(|e| panic!("Lapiz.Utilities.UnityMainThreadExecutor: {e}"))
});

impl UnityExecutor {
    fn new(queue: NonNull<raw::LapizTaskQueue>) -> Self {
        Self(Arc::new(Queue(queue)))
    }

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
}

/// A handle to a queue in Lapiz, which runs what is in it on the next frame.
#[derive(Debug)]
struct Queue(NonNull<raw::LapizTaskQueue>);

// SAFETY: Lapiz locks the queue, and any thread may free the handle.
unsafe impl Send for Queue {}
unsafe impl Sync for Queue {}

impl Queue {
    /// Queues a task to be polled, or cancels it if a scoped executor's container was
    /// disposed. Runs inside `Waker::wake`, on any thread, so the task itself does not
    /// continue here.
    fn push(&self, runnable: Runnable) {
        // SAFETY, for both: Lapiz passes the pointer from `Runnable::into_raw`, and
        // calls only one of them, once.
        unsafe extern "C" fn run(task: *mut c_void) {
            unsafe { from_raw(task) }.run();
        }
        unsafe extern "C" fn cancel(task: *mut c_void) {
            drop(unsafe { from_raw(task) });
        }
        unsafe fn from_raw(task: *mut c_void) -> Runnable {
            // SAFETY: as above, so it is not null.
            unsafe { Runnable::from_raw(NonNull::new_unchecked(task.cast())) }
        }
        let runnable = raw::LapizRunnable {
            run: Some(run),
            drop: Some(cancel),
            user_data: runnable.into_raw().as_ptr().cast(),
        };
        raw::safe::task_queue_push(self.0, runnable);
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        raw::safe::task_queue_free(self.0);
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
        sync::Arc,
        task::{Context, Poll, Waker},
    };

    use super::{Queue, UnityExecutor};
    use crate::{coroutine::yield_now, lapiz_raw::fake as lapiz};

    impl UnityExecutor {
        pub(crate) fn for_test() -> Self {
            Self(Arc::new(Queue(lapiz::queue_new())))
        }

        pub(crate) fn run_frame(&self) {
            lapiz::queue_run(self.0.0);
        }

        /// Runs frames until `future`, which is polled here, finishes.
        pub(crate) fn run_until<F: Future>(&self, future: F) -> F::Output {
            let mut future = pin!(future);
            let mut cx = Context::from_waker(Waker::noop());
            loop {
                if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
                    return output;
                }
                self.run_frame();
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn spawned_task_resumes_on_the_next_frame() {
        let executor = UnityExecutor::for_test();
        let handle = executor.spawn(yield_now());
        executor.run_frame();
        assert!(!handle.is_finished());
        executor.run_frame();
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
        lapiz::queue_close(executor.0.0);
        let new = executor.spawn(async {});
        assert!(executor.run_until(ready).is_err());
        assert!(executor.run_until(new).is_err());
    }
}
