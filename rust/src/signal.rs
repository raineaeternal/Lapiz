//! A flag that a future can wait for.

use std::{
    ffi::c_void,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
};

use atomic_waker::AtomicWaker;

use crate::lapiz_raw::LapizRunnable;

/// Set once, on any thread. Wakes the last task that polled it.
#[derive(Debug, Default)]
pub(crate) struct Signal {
    finished: AtomicBool,
    waker: AtomicWaker,
}

impl Signal {
    /// Ready once finished. Until then, saves the task's waker so that
    /// [`finish`](Self::finish) can get the task polled again.
    pub(crate) fn poll(&self, cx: &mut Context<'_>) -> Poll<()> {
        // Register first, so that a signal in between is not missed.
        self.waker.register(cx.waker());
        if self.finished.load(Ordering::Acquire) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }

    /// Sets the flag, then calls the saved waker, if any. What waking does is up to
    /// the executor that polled: usually it queues the task.
    pub(crate) fn finish(&self) {
        self.finished.store(true, Ordering::Release);
        self.waker.wake();
    }

    /// Work for Lapiz that finishes the signal when it runs.
    pub(crate) fn finisher(self: &Arc<Self>) -> LapizRunnable {
        // SAFETY, for both: Lapiz passes the pointer from `Arc::into_raw`, and calls
        // only one of them, once.
        unsafe extern "C" fn run(signal: *mut c_void) {
            unsafe { from_raw(signal) }.finish();
        }
        unsafe extern "C" fn cancel(signal: *mut c_void) {
            drop(unsafe { from_raw(signal) });
        }
        unsafe fn from_raw(signal: *mut c_void) -> Arc<Signal> {
            unsafe { Arc::from_raw(signal.cast_const().cast()) }
        }
        LapizRunnable {
            run: Some(run),
            drop: Some(cancel),
            user_data: Arc::into_raw(Arc::clone(self)).cast_mut().cast(),
        }
    }
}
