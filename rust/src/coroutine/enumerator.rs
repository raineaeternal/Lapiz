//! Rust futures as C# `IEnumerator`s.
//!
//! Rust async and Unity coroutines both split a function into steps, but Rust
//! waits for a `Waker` while Unity calls `IEnumerator.MoveNext`. Here each
//! `MoveNext` is one poll, and what the future waits for is what it yields:
//!
//! ```text
//!  Unity                     C++ shim            Rust
//!  ─────                     ────────            ────
//!  StartCoroutine
//!   └ MoveNext ────────────► run_future ───────► State::move_next
//!                                                 └ poll ─► .await
//!                                                            └ yield_return(x)
//!  waits for x ◄──────────── co_yield x ◄──────── Pending
//!   ⋮
//!   └ MoveNext ────────────► run_future ───────► State::move_next
//!                                                 ├ Signal::finish
//!                                                 └ poll ─► continues
//!  coroutine is over ◄────── returns ◄─────────── Ready
//! ```
//!
//! A future that waits for something else, such as I/O, yields null, which means
//! the next frame. Its waker sets a flag, and `MoveNext` polls once that is set.
//!
//! Unity's instructions keep their exact timing, because the future continues
//! inside `MoveNext`:
//!
//! ```text
//!  ├─ physics ─┬─ update ─┬─ render ─┬─ next frame
//!              │          │          │
//!   WaitForFixedUpdate   null    WaitForEndOfFrame
//! ```
//!
//! # Ownership
//!
//! The GC cannot see Rust's or C++'s memory, so each side keeps what it needs:
//!
//! ```text
//!  MonoBehaviour ─► Coroutine ─► IEnumerator ─► C++ coroutine frame
//!                                                      │ Box
//!                                                      ▼
//!    yielded object ◄── SafePtr (GC root) ── State ── future
//! ```
//!
//! When Unity stops the coroutine, nothing calls `MoveNext` again. The GC later
//! collects the `IEnumerator`, on any thread, which destroys the frame and drops
//! the future.

use std::{
    cell::RefCell,
    fmt::{self, Debug, Formatter},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker, ready},
};

use bs_cordl::{
    System::{Collections::IEnumerator, Exception},
    UnityEngine::{Coroutine, MonoBehaviour},
};
use libil2cpp::{Gc, Il2CppObject, NonNullGc, SafePtr};

use super::ext::Itself;
use crate::{
    Error, Result,
    exception::{self, IntoException},
    lapiz_raw as raw,
    signal::Signal,
};

/// Adds [`start_coroutine`](Self::start_coroutine) to `MonoBehaviour`, and so to
/// every class derived from it.
///
/// ```no_run
/// use lapiz_rs::{
///     Result, bs_cordl::UnityEngine::MonoBehaviour, coroutine::{self, StartCoroutine},
///     libil2cpp::Gc,
/// };
///
/// async fn fade_out() -> Result<()> {
///     coroutine::wait_for_seconds(0.5).await
/// }
///
/// # fn example(mut behaviour: Gc<MonoBehaviour>) -> Result<()> {
/// behaviour.start_coroutine(fade_out())?;
/// # Ok(())
/// # }
/// ```
pub trait StartCoroutine {
    /// Runs `future` as a coroutine of this object: C#'s
    /// `StartCoroutine(future.into_ienumerator())`.
    ///
    /// Like any coroutine, it runs until its first wait in this call. Unity
    /// stops it when the game object is deactivated or destroyed. See
    /// [`IntoIEnumerator`] for what the future can do.
    ///
    /// Give the result to `StopCoroutine` to stop it early, or
    /// [await it](super::CoroutineExt) in another coroutine. It is whatever
    /// Unity returns, which may be null, for example if the game object is
    /// inactive. Only call this on the main thread.
    fn start_coroutine<F, Via>(&mut self, future: F) -> Result<Gc<Coroutine>>
    where
        F: IntoIEnumerator<Via>;

    /// Like [`start_coroutine`](Self::start_coroutine), but returns the output
    /// of `future` to the caller, which may await it in a
    /// [`UnityExecutor`](crate::task::UnityExecutor) task or on any runtime:
    ///
    /// ```no_run
    /// # use lapiz_rs::{Result, bs_cordl::UnityEngine::MonoBehaviour, coroutine::{self, StartCoroutine}, libil2cpp::SafePtr};
    /// # fn read_screen() -> Vec<u8> { Vec::new() }
    /// async fn screenshot(mut behaviour: SafePtr<MonoBehaviour>) -> Result<Vec<u8>> {
    ///     behaviour
    ///         .run_coroutine(async {
    ///             coroutine::wait_for_end_of_frame().await?;
    ///             Ok(read_screen())
    ///         })
    ///         .await?
    /// }
    /// ```
    ///
    /// What must happen at an exact moment belongs inside `future`: a
    /// `UnityExecutor` task only continues on the next frame.
    ///
    /// The coroutine starts in this call, so only call this on the main thread.
    /// Dropping the returned future does not stop it. If Unity stops it, the
    /// returned future fails, but not before the GC collects the coroutine.
    fn run_coroutine<F>(
        &mut self,
        future: F,
    ) -> impl Future<Output = Result<F::Output>> + Send + use<Self, F>
    where
        Self: Sized,
        F: Future + Send + 'static,
        F::Output: Send + 'static;
}

impl StartCoroutine for MonoBehaviour {
    fn start_coroutine<F, Via>(&mut self, future: F) -> Result<Gc<Coroutine>>
    where
        F: IntoIEnumerator<Via>,
    {
        let coroutine = future.into_ienumerator()?;
        self.StartCoroutine_IEnumerator2(coroutine.into()).map_err(Error::from)
    }

    fn run_coroutine<F>(
        &mut self,
        future: F,
    ) -> impl Future<Output = Result<F::Output>> + Send + use<F>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let (sender, receiver) = output_channel();
        let started = self.start_coroutine(async move { sender.send(future.await) });
        // Null may also mean that it finished at once.
        let started = started.and_then(|coroutine| {
            if NonNullGc::new(coroutine).is_none() && !receiver.is_sent() {
                return Err(Error::new("Unity did not start the coroutine"));
            }
            Ok(())
        });
        async move {
            started?;
            receiver.await
        }
    }
}

/// Adds [`into_ienumerator`](Self::into_ienumerator) to futures, to pass them to
/// C# code that takes a coroutine. To start one yourself, use
/// [`start_coroutine`](StartCoroutine::start_coroutine).
///
/// Implemented for futures whose output is `()`, or a `Result` of that with a C#
/// [exception](IntoException) or an [`Error`]. A coroutine cannot return a value: for that, use
/// [`into_il2cpp_task`](crate::task::IntoIl2CppTask::into_il2cpp_task).
pub trait IntoIEnumerator<Via>: Future {
    /// A C# coroutine that runs this future.
    ///
    /// It starts when C# first calls `MoveNext`, which `StartCoroutine` does at
    /// once. Only `MoveNext` polls the future, so it runs on the main thread, and
    /// can await everything in [`coroutine`](crate::coroutine) as well as any
    /// other future. As in C#, it waits for one of Unity's instructions at a
    /// time, and does nothing else until that has finished.
    ///
    /// If the future gives an `Err`, this logs the [exception](IntoException)
    /// with `Debug.LogException` and ends the coroutine, which is what Unity does
    /// when a C# coroutine throws. A panic aborts the game.
    ///
    /// C# does not say when it stops a coroutine early. The future is then
    /// dropped when the GC collects the `IEnumerator`, on any thread, which is
    /// why it must be `Send`.
    fn into_ienumerator(self) -> Result<NonNullGc<IEnumerator>>;
}

/// What a future may return to become a C# coroutine: see [`IntoIEnumerator`].
///
/// The compiler infers `Via`, as for [`IntoException`].
#[diagnostic::on_unimplemented(
    message = "a C# coroutine cannot return a `{Self}`",
    label = "not `()` or a `Result<(), _>` with a C# exception",
    note = "for a result, use `run_coroutine` or `into_il2cpp_task`",
    note = "for another error, use `map_err`, for example with `lapiz_rs::Error::new`"
)]
pub trait CoroutineOutput<Via> {
    #[doc(hidden)]
    fn into_result(self) -> Result<(), NonNullGc<Exception>>;
}

impl CoroutineOutput<Itself> for () {
    fn into_result(self) -> Result<(), NonNullGc<Exception>> {
        Ok(())
    }
}

/// Also covers the nested results of a [`JoinHandle`](crate::task::JoinHandle).
impl<T, E, Via, ErrorVia> CoroutineOutput<(Via, ErrorVia)> for Result<T, E>
where
    T: CoroutineOutput<Via>,
    E: IntoException<ErrorVia>,
{
    fn into_result(self) -> Result<(), NonNullGc<Exception>> {
        self.map_err(E::into_exception)?.into_result()
    }
}

impl<F, Via> IntoIEnumerator<Via> for F
where
    F: Future + Send + 'static,
    F::Output: CoroutineOutput<Via>,
{
    fn into_ienumerator(self) -> Result<NonNullGc<IEnumerator>> {
        // SAFETY, for both: the shim passes the pointer from `Box::into_raw`,
        // never from two calls at once, and calls `drop_state` once, last.
        unsafe extern "C" fn move_next(state: *mut State, current: *mut *mut Il2CppObject) -> bool {
            match unsafe { &mut *state }.move_next() {
                Some(object) => {
                    unsafe { *current = object.get_pointer().cast_mut() };
                    true
                }
                None => false,
            }
        }
        unsafe extern "C" fn drop_state(state: *mut State) {
            drop(unsafe { Box::from_raw(state) });
        }
        let state = State::new(async move {
            if let Err(e) = self.await.into_result() {
                exception::log(e);
            }
        });
        raw::safe::enumerator_new(raw::LapizEnumerator {
            move_next: Some(move_next),
            user_data: Box::into_raw(Box::new(state)),
            drop: Some(drop_state),
        })
    }
}

/// Carries the output of a coroutine to the future that awaits it.
fn output_channel<T>() -> (Sender<T>, Receiver<T>) {
    let output = Arc::new(Output { value: Mutex::new(None), signal: Signal::default() });
    (Sender(Arc::clone(&output)), Receiver(output))
}

/// What the [`Sender`] and [`Receiver`] share.
struct Output<T> {
    value: Mutex<Option<T>>,
    /// Set after `value`, or when there will not be one.
    signal: Signal,
}

/// The coroutine's half. Dropping it without sending means there is no output.
struct Sender<T>(Arc<Output<T>>);

impl<T> Sender<T> {
    /// Stores the output and wakes the receiver.
    fn send(self, value: T) {
        *self.0.value.lock().unwrap() = Some(value);
        // Dropping `self` sets the signal.
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        self.0.signal.finish();
    }
}

/// The half of whoever awaits the output.
struct Receiver<T>(Arc<Output<T>>);

impl<T> Receiver<T> {
    fn is_sent(&self) -> bool {
        self.0.value.lock().unwrap().is_some()
    }
}

impl<T> Future for Receiver<T> {
    type Output = Result<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        ready!(self.0.signal.poll(cx));
        let value = self.0.value.lock().unwrap().take();
        Poll::Ready(value.ok_or_else(|| Error::new("Unity stopped the coroutine")))
    }
}

/// The Rust half of an `IEnumerator`.
pub struct State {
    /// `None` once it has finished.
    future: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    /// Whether to poll in the next `move_next`. Starts as true, for the first poll.
    woken: Arc<Woken>,
    /// What Unity is waiting for. `None` is the next frame.
    yielded: Option<Yielded>,
}

impl State {
    fn new(future: impl Future<Output = ()> + Send + 'static) -> Self {
        Self {
            future: Some(Box::pin(future)),
            woken: Arc::new(Woken(AtomicBool::new(true))),
            yielded: None,
        }
    }

    /// Polls the future if it was woken, and gives what it now waits for.
    ///
    /// What Unity should wait for next, where null is the next frame. `None` at
    /// the end.
    fn move_next(&mut self) -> Option<Gc<Il2CppObject>> {
        // Unity only gets here once the yielded instruction has finished.
        if let Some(yielded) = self.yielded.take() {
            yielded.signal.finish();
        }
        let future = self.future.as_mut()?;
        if self.woken.0.swap(false, Ordering::AcqRel) {
            let waker = Waker::from(Arc::clone(&self.woken));
            let mut cx = Context::from_waker(&waker);
            let (poll, slot) = with_slot(Slot::Empty, || future.as_mut().poll(&mut cx));
            if poll.is_ready() {
                self.future = None;
                return None;
            }
            self.yielded = match slot {
                Slot::Yielded(yielded) if yielded.is_awaited() => Some(yielded),
                _ => None,
            };
        }
        // `yielded` keeps the instruction alive until the next call.
        let instruction = self.yielded.as_ref().and_then(|yielded| yielded.instruction.as_ref());
        Some(instruction.map_or_else(Gc::null, SafePtr::as_gc))
    }
}

impl Debug for State {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("State").field("yielded", &self.yielded).finish_non_exhaustive()
    }
}

/// Fails unless a C# coroutine is polling the caller, which also means that this
/// is the main thread.
pub(super) fn require_coroutine() -> Result<()> {
    SLOT.with_borrow(|slot| match slot {
        Slot::Outside => Err(Error::new(
            "only a C# coroutine can wait for this: start one with `start_coroutine`",
        )),
        _ => Ok(()),
    })
}

/// Makes the C# coroutine that is polling the caller yield `instruction`, or
/// null if there is none. The signal is set once Unity continues the coroutine.
pub(super) fn yield_return(instruction: Option<SafePtr<Il2CppObject>>) -> Result<Arc<Signal>> {
    require_coroutine()?;
    SLOT.with_borrow_mut(|slot| match slot {
        Slot::Yielded(yielded) if yielded.is_awaited() => {
            Err(Error::new("a C# coroutine can only wait for one instruction at a time"))
        }
        _ => {
            let signal = Arc::new(Signal::default());
            *slot = Slot::Yielded(Yielded { instruction, signal: Arc::clone(&signal) });
            Ok(signal)
        }
    })
}

/// Runs `poll` for a future that does not belong to the coroutine polling the
/// caller, if any, and so must not use it to wait.
pub(crate) fn outside_coroutine<T>(poll: impl FnOnce() -> T) -> T {
    with_slot(Slot::Outside, poll).0
}

thread_local! {
    /// How a future tells the `IEnumerator` that is polling it what to yield. A
    /// future can only reach its poller through the waker, which cannot carry an
    /// object.
    // Already const; the lint misfires on Android's thread_local expansion.
    #[allow(clippy::missing_const_for_thread_local)]
    static SLOT: RefCell<Slot> = const { RefCell::new(Slot::Outside) };
}

/// What the coroutine being polled on this thread has asked to yield.
#[derive(Debug)]
enum Slot {
    /// No C# coroutine is polling.
    Outside,
    /// One is, and has nothing to yield yet.
    Empty,
    /// One is, and will yield this.
    Yielded(Yielded),
}

/// Runs `poll` with this slot, and returns what became of it.
fn with_slot<T>(slot: Slot, poll: impl FnOnce() -> T) -> (T, Slot) {
    let outer = SLOT.replace(slot);
    let output = poll();
    (output, SLOT.replace(outer))
}

/// An instruction for Unity, and the signal that continues its future afterwards.
#[derive(Debug)]
struct Yielded {
    instruction: Option<SafePtr<Il2CppObject>>,
    signal: Arc<Signal>,
}

impl Yielded {
    /// False if the future that asked for this was dropped, for example because
    /// another branch of a `select!` was ready.
    fn is_awaited(&self) -> bool {
        Arc::strong_count(&self.signal) > 1
    }
}

/// A coroutine's waker. It only sets a flag, because Unity decides when to call
/// `move_next`, which polls if the flag is set.
struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.store(true, Ordering::Release);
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
    };

    use super::{State, outside_coroutine, output_channel, require_coroutine, yield_return};
    use crate::{Result, coroutine::yield_now, task::UnityExecutor};

    /// Waits as `CSharpCoroutine` does, but yields null, because tests have no
    /// il2cpp objects.
    async fn wait() -> Result<()> {
        let signal = yield_return(None)?;
        poll_fn(|cx| signal.poll(cx)).await;
        Ok(())
    }

    #[test]
    fn each_wait_takes_one_move_next() {
        let steps = Arc::new(AtomicUsize::new(0));
        let counter = steps.clone();
        let mut state = State::new(async move {
            counter.store(1, Ordering::Relaxed);
            wait().await.unwrap();
            counter.store(2, Ordering::Relaxed);
            yield_now().await;
            counter.store(3, Ordering::Relaxed);
            wait().await.unwrap();
        });
        assert_eq!(steps.load(Ordering::Relaxed), 0, "must not start before MoveNext");
        for step in 1..=3 {
            assert!(state.move_next().is_some());
            assert_eq!(steps.load(Ordering::Relaxed), step);
        }
        assert!(state.move_next().is_none());
        assert!(state.move_next().is_none(), "must stay finished");
    }

    #[test]
    fn waits_for_one_instruction_at_a_time() {
        let mut state = State::new(async {
            let first = yield_return(None).unwrap();
            assert!(yield_return(None).is_err());
            // Nothing waits for it any more, so another one may take its place.
            drop(first);
            wait().await.unwrap();
        });
        assert!(state.move_next().is_some());
        assert!(state.move_next().is_none());
    }

    #[test]
    fn waits_need_a_coroutine() {
        assert!(require_coroutine().is_err());
        let mut state = State::new(async {
            assert!(require_coroutine().is_ok());
            assert!(outside_coroutine(require_coroutine).is_err());
        });
        assert!(state.move_next().is_none());
        assert!(require_coroutine().is_err());

        let executor = UnityExecutor::for_test();
        assert!(executor.run_until(executor.run(wait())).unwrap().is_err());
    }

    #[test]
    fn waits_for_an_executor_task() {
        let executor = UnityExecutor::for_test();
        let handle = executor.spawn(async {});
        let mut state = State::new(async move { handle.await.unwrap() });
        assert!(state.move_next().is_some());
        assert!(state.move_next().is_some());
        executor.run_frame();
        assert!(state.move_next().is_none());
    }

    #[test]
    fn an_executor_task_waits_for_a_coroutine() {
        let executor = UnityExecutor::for_test();
        let (sender, receiver) = output_channel();
        let handle = executor.spawn(receiver);
        let mut state = State::new(async move {
            wait().await.unwrap();
            sender.send(42);
        });
        assert!(state.move_next().is_some());
        executor.run_frame();
        assert!(!handle.is_finished());
        assert!(state.move_next().is_none());
        assert_eq!(executor.run_until(handle), Ok(Ok(42)));
    }

    #[test]
    fn a_stopped_coroutine_is_an_error() {
        let executor = UnityExecutor::for_test();
        let (sender, receiver) = output_channel();
        let mut state = State::new(async move {
            wait().await.unwrap();
            sender.send(42);
        });
        assert!(state.move_next().is_some());
        drop(state);
        assert!(executor.run_until(receiver).is_err());
    }

    #[test]
    fn dropping_drops_the_future() {
        let alive = Arc::new(());
        let held = alive.clone();
        let mut state = State::new(async move {
            let _held = held;
            pending::<()>().await;
        });
        assert!(state.move_next().is_some());
        drop(state);
        assert_eq!(Arc::strong_count(&alive), 1);
    }
}
