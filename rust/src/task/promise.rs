//! Rust futures as C# `Task`s.
//!
//! ```text
//!  into_il2cpp_task() ──► Driver polls the future ──► Pending ──► returns
//!         │                  ▲                           │
//!         ▼                  └─── Waker::wake ◄──────────┘
//!  C# Task ◄── TaskCompletionSource ◄── Promise ◄── Ready
//! ```
//!
//! There is no executor: the future is polled in the call, and then in each
//! `wake`, on whichever thread that happens. C# runs an `async` method the same
//! way after `ConfigureAwait(false)`.

use std::{
    future::{Future, poll_fn},
    marker::PhantomData,
    pin::Pin,
    ptr::NonNull,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    task::{Context, Wake, Waker},
};

use bs_cordl::System::{
    Exception,
    Threading::Tasks::{Task, Task_1, TaskCompletionSource_1},
};
use libil2cpp::{Argument, NonNullGc, RefType, Returned, SafePtr, Type, thread};

use crate::{
    Error, Result,
    coroutine::enumerator::outside_coroutine,
    exception::IntoException,
};

/// Adds [`into_il2cpp_task`](Self::into_il2cpp_task) to futures, so that C# can
/// await them.
///
/// The future's output decides the type of the task:
///
/// | Output | C# task |
/// | --- | --- |
/// | `()` | `Task` |
/// | a C# type `T`, such as `bool` or `Gc<Il2CppString>` | `Task<T>` |
/// | a `Result` of these | the same, which faults if there is an [exception](IntoException) |
///
/// ```no_run
/// use lapiz_rs::{
///     Result, bs_cordl::System::Threading::Tasks::Task_1, libil2cpp::NonNullGc,
///     task::{IntoIl2CppTask, UnityExecutor},
/// };
///
/// // For Unity APIs: runs on the main thread, and completes the C# task there.
/// fn on_main(main: &UnityExecutor) -> Result<NonNullGc<Task_1<bool>>> {
///     main.spawn(async { true }).into_il2cpp_task()
/// }
///
/// // Runs here until its first wait, then on the threads that wake it.
/// fn anywhere() -> Result<NonNullGc<Task_1<i32>>> {
///     async { 40 + 2 }.into_il2cpp_task()
/// }
/// ```
///
/// The compiler infers `Via`, as for [`TaskOutput`].
pub trait IntoIl2CppTask<Via>: Future {
    /// `Task`, or `Task_1<T>` if the future has a result.
    type Task: RefType;

    /// Starts this future and returns a C# task that completes with it.
    ///
    /// Like a C# `async` method, it runs in this call until it first has to
    /// wait. After that it continues inside whatever wakes it, on that thread,
    /// so it should not do long work or wake itself in a loop. To choose where
    /// it runs, spawn it first and call this on the join handle. Unity APIs need
    /// [`UnityExecutor::spawn`](super::UnityExecutor::spawn).
    ///
    /// If the future is dropped before it finishes, the task is canceled. C#
    /// cannot cancel the future.
    ///
    /// The calling thread must be attached to IL2CPP. The threads that wake the
    /// future need not be. The task is not rooted: return it to C#, or hold it
    /// in a [`SafePtr`].
    fn into_il2cpp_task(self) -> Result<NonNullGc<Self::Task>>;
}

/// What a future may return to become a C# task: see [`IntoIl2CppTask`].
///
/// `Via` tells the kinds of output apart. The compiler infers it. It exists
/// because Rust would otherwise reject these implementations as overlapping.
#[diagnostic::on_unimplemented(
    message = "a C# task cannot return a `{Self}`",
    label = "not `()`, a C# type, or a `Result` of these"
)]
pub trait TaskOutput<Via> {
    /// The type of the C# task.
    type Task: RefType;
    /// What the `TaskCompletionSource` holds.
    #[doc(hidden)]
    type Value: Type + Argument + Returned;

    #[doc(hidden)]
    fn into_value(self) -> Result<Self::Value, NonNullGc<Exception>>;
    #[doc(hidden)]
    fn task(task: NonNullGc<Task_1<Self::Value>>) -> NonNullGc<Self::Task>;
}

/// A [`TaskOutput`] without a result: `()`.
#[derive(Debug)]
pub enum NoValue {}

/// A [`TaskOutput`] that is a C# type.
#[derive(Debug)]
pub enum Value {}

/// A [`TaskOutput`] by way of `Via`, or an [`IntoException`] by way of `ErrorVia`.
#[derive(Debug)]
pub struct Fallible<Via, ErrorVia>(PhantomData<(Via, ErrorVia)>);

impl TaskOutput<NoValue> for () {
    type Task = Task;
    // C# has no `Task<void>`. Every `Task<TResult>` is a `Task`, and nothing
    // looks at the result.
    type Value = bool;

    fn into_value(self) -> Result<bool, NonNullGc<Exception>> {
        Ok(true)
    }

    fn task(task: NonNullGc<Task_1<bool>>) -> NonNullGc<Task> {
        NonNull::from(task).cast::<Task>().into()
    }
}

impl<T> TaskOutput<Value> for T
where
    T: Type + Argument + Returned,
    Task_1<T>: RefType,
{
    type Task = Task_1<T>;
    type Value = T;

    fn into_value(self) -> Result<T, NonNullGc<Exception>> {
        Ok(self)
    }

    fn task(task: NonNullGc<Task_1<T>>) -> NonNullGc<Task_1<T>> {
        task
    }
}

/// Also covers the nested results of a [`JoinHandle`](super::JoinHandle).
impl<T, E, Via, ErrorVia> TaskOutput<Fallible<Via, ErrorVia>> for Result<T, E>
where
    T: TaskOutput<Via>,
    E: IntoException<ErrorVia>,
{
    type Task = T::Task;
    type Value = T::Value;

    fn into_value(self) -> Result<T::Value, NonNullGc<Exception>> {
        self.map_err(E::into_exception)?.into_value()
    }

    fn task(task: NonNullGc<Task_1<T::Value>>) -> NonNullGc<T::Task> {
        T::task(task)
    }
}

impl<F, Via> IntoIl2CppTask<Via> for F
where
    F: Future + Send + 'static,
    F::Output: TaskOutput<Via>,
    <F::Output as TaskOutput<Via>>::Value: 'static,
{
    type Task = <F::Output as TaskOutput<Via>>::Task;

    fn into_il2cpp_task(self) -> Result<NonNullGc<Self::Task>> {
        let promise = Promise::new()?;
        let task = promise.task()?;
        let mut future = Box::pin(async move {
            promise.complete(self.await.into_value());
        });
        Driver::start(poll_fn(move |cx| {
            // SAFETY: the guard is dropped before any that was made earlier.
            let _attached = unsafe { thread::attach() };
            future.as_mut().poll(cx)
        }));
        Ok(F::Output::task(task))
    }
}

/// Completes a C# task once. Dropping it unused cancels the task, so that C#
/// does not wait forever.
struct Promise<T>(Option<SafePtr<TaskCompletionSource_1<T>>>)
where
    T: Type + Argument + Returned;

impl<T> Promise<T>
where
    T: Type + Argument + Returned,
{
    /// Makes the C# object that controls the task.
    fn new() -> Result<Self> {
        let source = TaskCompletionSource_1::New_0().map_err(Error::from)?;
        Ok(Self(Some(source.into())))
    }

    /// The C# task that this completes, to give to C#.
    fn task(&self) -> Result<NonNullGc<Task_1<T>>> {
        let mut source = self.0.as_ref().expect("the promise is unused").as_weak();
        let task = source.get_Task().map_err(Error::from)?;
        NonNullGc::new(task).ok_or_else(|| Error::new("the TaskCompletionSource has no task"))
    }

    /// C# code that awaits the task may run inside this call.
    fn complete(mut self, result: Result<T, NonNullGc<Exception>>) {
        let Some(source) = &self.0 else { return };
        let mut source = source.as_weak();
        let completed = match result {
            Ok(value) => source.TrySetResult(value),
            Err(e) => source.TrySetException(e.into()),
        };
        if completed.is_ok() {
            self.0 = None;
        }
    }
}

impl<T> Drop for Promise<T>
where
    T: Type + Argument + Returned,
{
    fn drop(&mut self) {
        if let Some(source) = self.0.take() {
            // SAFETY: as in `into_il2cpp_task`.
            let _attached = unsafe { thread::attach() };
            // Does nothing if the task has completed. There is nobody to tell if
            // this fails.
            let _ = source.as_weak().TrySetCanceled_0();
        }
    }
}

/// Polls a future on whichever thread wakes it. It is its own waker, so it lives
/// for as long as something may still wake the future.
///
/// ```text
///          wake: polls           wake, while polling
///   IDLE ─────────────► POLLING ────────────────────► WOKEN
///    ▲                   │   ▲                          │
///    └───── Pending ─────┘   └──────── polls again ─────┘
/// ```
///
/// It stays in `POLLING` or `WOKEN` at the end, so that later wakes do nothing.
struct Driver {
    state: AtomicU8,
    /// Empty while it is being polled, and at the end.
    future: Mutex<Option<BoxFuture>>,
}

type BoxFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

impl Driver {
    /// Waiting for a wake. Nobody is polling.
    const IDLE: u8 = 0;
    /// A thread is polling.
    const POLLING: u8 = 1;
    /// Woken, so whoever is polling must poll once more.
    const WOKEN: u8 = 2;

    /// Polls `future` for the first time.
    fn start(future: impl Future<Output = ()> + Send + 'static) {
        let state = AtomicU8::new(Self::IDLE);
        Arc::new(Self { state, future: Mutex::new(Some(Box::pin(future))) }).wake();
    }

    /// Polls the future, again if it was woken meanwhile, until it waits or ends.
    ///
    /// Only for the caller that moved `state` away from `IDLE`.
    fn run(self: &Arc<Self>) {
        let waker = Waker::from(Arc::clone(self));
        let mut cx = Context::from_waker(&waker);
        loop {
            let Some(mut future) = self.future.lock().unwrap().take() else { return };
            self.state.swap(Self::POLLING, Ordering::AcqRel);
            // The waits of a coroutine that happens to wake this are not for it.
            if outside_coroutine(|| future.as_mut().poll(&mut cx)).is_ready() {
                return;
            }
            // Before `IDLE`, because another thread may poll it from then on.
            *self.future.lock().unwrap() = Some(future);
            let idle = self.state.compare_exchange(
                Self::POLLING,
                Self::IDLE,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            if idle.is_ok() {
                return;
            }
        }
    }
}

impl Wake for Driver {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    /// Polls right here if nobody else is. Otherwise the thread that is polling sees
    /// `WOKEN` and polls again.
    fn wake_by_ref(self: &Arc<Self>) {
        if self.state.swap(Self::WOKEN, Ordering::AcqRel) == Self::IDLE {
            self.run();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        future::{pending, poll_fn},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        task::Poll,
        thread,
    };

    use super::Driver;
    use crate::{coroutine::yield_now, task::UnityExecutor};

    #[test]
    fn starts_at_once_and_continues_where_it_is_woken() {
        let executor = UnityExecutor::for_test();
        let steps = Arc::new(AtomicUsize::new(0));
        let (counter, handle) = (steps.clone(), executor.spawn(async {}));
        Driver::start(async move {
            counter.store(1, Ordering::Relaxed);
            handle.await.unwrap();
            counter.store(2, Ordering::Relaxed);
        });
        assert_eq!(steps.load(Ordering::Relaxed), 1);
        executor.run_frame();
        assert_eq!(steps.load(Ordering::Relaxed), 2, "must run inside the wake");
    }

    #[test]
    fn a_wake_while_polling_polls_again() {
        let done = Arc::new(());
        let held = done.clone();
        Driver::start(async move {
            let _held = held;
            for _ in 0..100_000 {
                yield_now().await;
            }
        });
        assert_eq!(Arc::strong_count(&done), 1, "must finish, without overflowing the stack");
    }

    #[test]
    fn is_dropped_when_nothing_can_wake_it() {
        let alive = Arc::new(());
        let held = alive.clone();
        Driver::start(async move {
            let _held = held;
            pending::<()>().await;
        });
        assert_eq!(Arc::strong_count(&alive), 1);
    }

    #[test]
    fn concurrent_wakes_are_not_lost() {
        for _ in 0..200 {
            let (done, wakes) = (Arc::new(()), Arc::new(AtomicUsize::new(0)));
            let (held, seen) = (done.clone(), wakes.clone());
            let mut threads = Vec::new();
            let (send, receive) = std::sync::mpsc::channel();
            Driver::start(poll_fn(move |cx| {
                let _held = &held;
                let _ = send.send(cx.waker().clone());
                if seen.load(Ordering::Acquire) == 4 { Poll::Ready(()) } else { Poll::Pending }
            }));
            let waker = receive.recv().unwrap();
            for _ in 0..4 {
                let (waker, wakes) = (waker.clone(), wakes.clone());
                threads.push(thread::spawn(move || {
                    wakes.fetch_add(1, Ordering::Release);
                    waker.wake();
                }));
            }
            threads.into_iter().for_each(|thread| thread.join().unwrap());
            assert_eq!(Arc::strong_count(&done), 1, "the last wake must finish the future");
        }
    }
}
