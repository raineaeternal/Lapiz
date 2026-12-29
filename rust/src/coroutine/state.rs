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
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Wake, Waker},
};

use libil2cpp::{Gc, Il2CppObject, SafePtr};

use crate::{Error, Result, signal::Signal};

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
    pub(super) fn new(future: impl Future<Output = ()> + Send + 'static) -> Self {
        Self {
            future: Some(Box::pin(future)),
            woken: Arc::new(Woken(AtomicBool::new(true))),
            yielded: None,
        }
    }

    /// Polls the future if it was woken. Gives what Unity should wait for next, where
    /// null is the next frame, or `None` at the end.
    pub(super) fn move_next(&mut self) -> Option<Gc<Il2CppObject>> {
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
pub(super) mod tests {
    use std::{
        future::{pending, poll_fn},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use super::{State, outside_coroutine, require_coroutine, yield_return};
    use crate::{Result, coroutine::yield_now, task::UnityExecutor};

    /// Waits as `CSharpCoroutine` does, but yields null, because tests have no
    /// il2cpp objects.
    pub async fn wait() -> Result<()> {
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
