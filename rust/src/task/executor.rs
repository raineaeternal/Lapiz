//! The main-thread executor: a run queue owned by a Zenject container, which
//! empties it once per frame.

use std::{
    ffi::c_void,
    future::{Future, poll_fn},
    mem,
    pin::Pin,
    ptr,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use async_task::{FallibleTask, Runnable};
use libil2cpp::{Il2CppObject, unsafe_impl_reference_type};

use crate::{
    Error, Result,
    callback::{self, UserData, drop_raw},
    error::check,
    lapiz_raw as raw,
    zenject::DiContainer,
};

/// Runs a closure on the main thread through Lapiz's `MainThreadScheduler`:
/// immediately if already there, otherwise on its next tick. This does not need
/// an [`UnityExecutor`].
pub fn schedule<F>(f: F) -> Result<()>
where
    F: FnOnce() + Send + 'static,
{
    check(unsafe { raw::lapiz_async_schedule(callback::once(f)) })
}

/// Runs futures on the Unity main thread, for as long as the Zenject container
/// it was installed into lives.
///
/// This is a handle: clones share one executor, and any thread may use them.
/// Get one from [`install`](Self::install), from [`resolve`](Self::resolve), or
/// by injecting a [`MainThreadExecutor`] into an affinity hook.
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
        check(unsafe { raw::lapiz_executor_install(container, executor.clone().into_raw()) })?;
        Ok(executor)
    }

    /// This mod's executor in `container` or its closest parent that has one.
    pub fn resolve(container: &mut DiContainer) -> Result<Option<Self>> {
        let object = unsafe { raw::lapiz_executor_resolve(container) };
        // SAFETY: the shim returns null or a live MainThreadExecutor.
        match unsafe { object.cast::<MainThreadExecutor>().as_ref() } {
            Some(object) => Ok(Some(object.executor())),
            None if unsafe { raw::lapiz_last_error() }.is_null() => Ok(None),
            None => Err(Error::last()),
        }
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
        // SAFETY: only `UnityExecutor::into_raw` makes these objects, and they own
        // their UnityExecutor until they are collected.
        unsafe {
            let user_data = raw::lapiz_executor_user_data(ptr::from_ref(self).cast_mut().cast());
            UserData::<UnityExecutor>::borrow(user_data).clone()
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

/// Lets other tasks run. In an [`UnityExecutor`] task, this waits for the next frame.
pub async fn yield_now() {
    let mut yielded = false;
    poll_fn(|cx| {
        if mem::replace(&mut yielded, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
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
    // SAFETY: null or a class, which is never freed.
    unsafe { raw::lapiz_executor_class().as_ref() }
        .unwrap_or_else(|| panic!("LapizRs.MainThreadExecutor: {}", Error::last()))
});

impl UnityExecutor {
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
        unsafe extern "C" fn tick(user_data: *mut c_void) {
            unsafe { UserData::<UnityExecutor>::borrow(user_data) }.0.run();
        }
        unsafe extern "C" fn close(user_data: *mut c_void) {
            unsafe { UserData::<UnityExecutor>::borrow(user_data) }.0.close();
        }
        raw::LapizExecutor {
            tick: Some(tick),
            close: Some(close),
            user_data: UserData::new(self).into_raw(),
            drop: Some(drop_raw::<UnityExecutor>),
        }
    }
}

/// Tasks to poll on the next frame, or `None` once closed.
#[derive(Debug)]
struct Queue(Mutex<Option<Vec<Runnable>>>);

impl Queue {
    fn push(&self, runnable: Runnable) {
        let rejected = match &mut *self.0.lock().unwrap() {
            Some(ready) => {
                ready.push(runnable);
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

    use super::{UnityExecutor, yield_now};

    impl UnityExecutor {
        pub(in crate::task) fn for_test() -> Self {
            Self(Default::default())
        }

        /// Runs frames until `future`, which is polled here, finishes.
        pub(in crate::task) fn run_until<F: Future>(&self, future: F) -> F::Output {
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
