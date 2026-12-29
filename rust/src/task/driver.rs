//! Polls the futures behind C# tasks, without an executor.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    task::{Context, Wake, Waker},
};

use crate::coroutine::state::outside_coroutine;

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
pub(super) struct Driver {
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
    pub(super) fn start(future: impl Future<Output = ()> + Send + 'static) {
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
