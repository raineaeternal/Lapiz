//! The main-thread executor: a run queue owned by a Zenject container, which
//! empties it once per frame.
//!
//! The queue is in `liblapiz.so`, and all mods share it. Lapiz sees each task only as
//! a [`raw::LapizRunnable`], so mods need not agree on a Rust version.

use std::{
    ffi::c_void,
    future::Future,
    pin::Pin,
    ptr::NonNull,
    sync::Arc,
    task::{Context, Poll},
};

use async_task::{FallibleTask, Runnable};
use libil2cpp::{Il2CppObject, NonNullGc, unsafe_impl_reference_type};

use crate::{
    Error, Result,
    lapiz_raw as raw,
    zenject::DiContainer,
};

/// Runs futures on the Unity main thread, for as long as the Zenject container
/// it was installed into lives.
///
/// All mods share one executor per container. This is a handle to it, which any
/// thread may use and clone.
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
    /// If `container` or a parent of it already has one, from this mod or another,
    /// that one is returned instead.
    ///
    /// When the container is disposed, unfinished tasks are cancelled: at once
    /// if they are ready to run, otherwise when they next wake.
    pub fn install(container: &mut DiContainer) -> Result<Self> {
        Self::of(raw::safe::executor_install(container.into())?)
    }

    /// The executor in `container` or its closest parent that has one.
    pub fn resolve(container: &mut DiContainer) -> Result<Option<Self>> {
        let object = raw::safe::executor_resolve(container.into())?;
        object.map(Self::of).transpose()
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
        UnityExecutor::of(self.into()).expect("the executor has a queue")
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

// Asks Lapiz for the class, which also registers it if that has not happened yet.
unsafe_impl_reference_type!(in ::libil2cpp for MainThreadExecutor.object => Lapiz.Utilities.MainThreadExecutor {
    raw::safe::executor_class().unwrap_or_else(|e| panic!("Lapiz.Utilities.MainThreadExecutor: {e}"))
});

impl UnityExecutor {
    fn of(object: NonNullGc<MainThreadExecutor>) -> Result<Self> {
        let queue = raw::safe::executor_queue(object)?;
        Ok(Self(Arc::new(Queue(queue))))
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
    /// Queues a task to be polled, or cancels it if the executor's container was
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
