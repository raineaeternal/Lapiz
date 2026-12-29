//! Carries the output of a coroutine to whoever awaits it.

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, ready},
};

use crate::{Error, Result, signal::Signal};

/// The two halves. The [`Receiver`] is a future.
pub(super) fn output_channel<T>() -> (Sender<T>, Receiver<T>) {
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
pub(super) struct Sender<T>(Arc<Output<T>>);

impl<T> Sender<T> {
    /// Stores the output and wakes the receiver.
    pub(super) fn send(self, value: T) {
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
pub(super) struct Receiver<T>(Arc<Output<T>>);

impl<T> Receiver<T> {
    pub(super) fn is_sent(&self) -> bool {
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

#[cfg(test)]
mod tests {
    use super::output_channel;
    use crate::{
        coroutine::state::{State, tests::wait},
        task::UnityExecutor,
    };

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

}
