//! A flag that a future can wait for.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    task::{Context, Poll},
};

use atomic_waker::AtomicWaker;

/// Set once, on any thread. Wakes the last task that polled it.
#[derive(Debug, Default)]
pub struct Signal {
    finished: AtomicBool,
    waker: AtomicWaker,
}

impl Signal {
    pub(crate) fn poll(&self, cx: &mut Context<'_>) -> Poll<()> {
        // Register first, so that a signal in between is not missed.
        self.waker.register(cx.waker());
        if self.finished.load(Ordering::Acquire) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }

    pub(crate) fn finish(&self) {
        self.finished.store(true, Ordering::Release);
        self.waker.wake();
    }
}
