//! C# `Task`s as Rust futures.

use std::{
    future::Future,
    pin::Pin,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, ready},
    time::Duration,
};

use atomic_waker::AtomicWaker;
use bs_cordl::System::Threading::Tasks::{Task, Task_1};
use libil2cpp::{Argument, Gc, Il2CppException, NonNullGc, Returned, SafePtr, Type};

use super::TaskExt;
use crate::{Error, Result, lapiz_raw as raw};

/// A [`Future`] over a C# `Task`. Usually made by [`TaskExt::as_task`].
///
/// Fails with the C# exception if the task faulted or was canceled. Dropping
/// the future does not cancel the C# task.
#[derive(Debug)]
#[must_use = "futures do nothing unless awaited"]
pub struct CSharpTask {
    /// Rooted, so the GC cannot free the task between polls. `Err` if there is
    /// no task to wait for.
    task: Result<SafePtr<Task>>,
    completion: Completion,
}

impl CSharpTask {
    /// Wraps a C# `Task`. For a nullable `Gc`, use [`TaskExt::as_task`].
    pub fn new(task: NonNullGc<Task>) -> Self {
        Self { task: Ok(SafePtr::new(task)), completion: Completion::default() }
    }
}

/// A [`Future`] over a C# `Task<TResult>`, yielding its result. Usually made by
/// [`TaskExt::as_task`].
///
/// Behaves like [`CSharpTask`]. A reference result arrives as a `Gc<T>`, which
/// may be null and does not keep the object alive.
#[derive(Debug)]
#[must_use = "futures do nothing unless awaited"]
pub struct CSharpTaskResult<T>
where
    T: Type + Argument + Returned,
{
    /// As in [`CSharpTask`].
    task: Result<SafePtr<Task_1<T>>>,
    completion: Completion,
}

impl<T> CSharpTaskResult<T>
where
    T: Type + Argument + Returned,
{
    /// Wraps a C# `Task<TResult>`. For a nullable `Gc`, use
    /// [`TaskExt::as_task`].
    pub fn new(task: NonNullGc<Task_1<T>>) -> Self {
        Self { task: Ok(SafePtr::new(task)), completion: Completion::default() }
    }
}

/// Waits for `duration` using C#'s `Task.Delay`, on any executor.
///
/// Prefer your runtime's own timer if you have one. This one makes several
/// IL2CPP calls and allocates C# objects, which Rust timers avoid. With Tokio,
/// from a [`UnityExecutor`](super::UnityExecutor) task:
///
/// ```ignore
/// tokio.spawn(async { tokio::time::sleep(duration).await }).await?;
/// ```
///
/// The `async` block matters: `tokio::time::sleep` panics when called outside
/// a Tokio runtime, and a panic in a main-thread task aborts the game.
pub async fn sleep(duration: Duration) -> Result<()> {
    let millis = duration.as_millis().try_into().unwrap_or(i32::MAX);
    Task::Delay_i32_2(millis).as_task().await
}

impl From<NonNullGc<Task>> for CSharpTask {
    fn from(task: NonNullGc<Task>) -> Self {
        Self::new(task)
    }
}

impl<T> From<NonNullGc<Task_1<T>>> for CSharpTaskResult<T>
where
    T: Type + Argument + Returned,
{
    fn from(task: NonNullGc<Task_1<T>>) -> Self {
        Self::new(task)
    }
}

/// A future that fails with the error, for when there is no task to await.
impl From<Error> for CSharpTask {
    fn from(e: Error) -> Self {
        Self { task: Err(e), completion: Completion::default() }
    }
}

/// A future that fails with the error, for when there is no task to await.
impl<T> From<Error> for CSharpTaskResult<T>
where
    T: Type + Argument + Returned,
{
    fn from(e: Error) -> Self {
        Self { task: Err(e), completion: Completion::default() }
    }
}

impl Future for CSharpTask {
    type Output = Result<()>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let task = this.task.as_ref().map_err(Clone::clone)?;
        this.completion.poll(task.as_weak(), cx)
    }
}

impl<T> Future for CSharpTaskResult<T>
where
    T: Type + Argument + Returned,
{
    type Output = Result<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let mut task = this.task.as_ref().map_err(Clone::clone)?.as_weak();
        // Every `Task<TResult>` is a `Task`.
        let base = NonNullGc::from(NonNull::from(task).cast::<Task>());
        ready!(this.completion.poll(base, cx))?;
        Poll::Ready(task.get_Result().map_err(exception))
    }
}

/// Waits for a C# task to complete, with as few IL2CPP calls as possible: one
/// to see whether it is already done, one to be told when it is, and none for
/// the polls in between.
#[derive(Debug, Default)]
struct Completion(Option<Arc<Signal>>);

/// Set by the C# continuation.
#[derive(Debug, Default)]
pub struct Signal {
    completed: AtomicBool,
    waker: AtomicWaker,
}

impl Completion {
    /// Ready once `task`, which must be the same one each time, has completed.
    /// Fails if it faulted or was canceled.
    fn poll(&mut self, mut task: NonNullGc<Task>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        if let Some(signal) = &self.0 {
            // Register first, so that a completion in between is not missed.
            signal.waker.register(cx.waker());
            if !signal.completed.load(Ordering::Acquire) {
                return Poll::Pending;
            }
        } else if !task.get_IsCompleted().map_err(exception)? {
            let signal = Arc::new(Signal::default());
            signal.waker.register(cx.waker());
            // Also signals if the task has completed since the check above.
            signal_on_completion(task, Arc::clone(&signal))?;
            self.0 = Some(signal);
            return Poll::Pending;
        }

        if !task.get_IsCompletedSuccessfully().map_err(exception)? {
            // Like C#'s `await`, this throws the exception of a failed task.
            let result = task.GetAwaiter().and_then(|mut awaiter| awaiter.GetResult());
            result.map_err(exception)?;
        }
        Poll::Ready(Ok(()))
    }
}

/// Asks C# to set `signal` when `task` completes, on whichever thread
/// completes it.
fn signal_on_completion(task: NonNullGc<Task>, signal: Arc<Signal>) -> Result<()> {
    // SAFETY, for both: the shim passes the pointer from `Arc::into_raw`, and
    // calls `drop_signal` once, last.
    unsafe extern "C" fn complete(signal: *const Signal) {
        let signal = unsafe { &*signal };
        signal.completed.store(true, Ordering::Release);
        signal.waker.wake();
    }
    unsafe extern "C" fn drop_signal(signal: *const Signal) {
        drop(unsafe { Arc::from_raw(signal) });
    }
    let continuation = raw::LapizTaskContinuation {
        invoke: Some(complete),
        user_data: Arc::into_raw(signal),
        drop: Some(drop_signal),
    };
    raw::safe::task_on_completed(task, continuation)
}

/// The error for an exception that a `bs_cordl` call returned.
pub(super) fn exception(e: Gc<Il2CppException>) -> Error {
    Error::new(e.to_string())
}
