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
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    use super::output_channel;
    use crate::coroutine::state::{State, tests::wait};

    #[test]
    fn the_receiver_gets_the_output() {
        let (sender, receiver) = output_channel();
        let mut receiver = pin!(receiver);
        let mut cx = Context::from_waker(Waker::noop());
        let mut state = State::new(async move {
            wait().await.unwrap();
            sender.send(42);
        });
        assert!(state.move_next().is_some());
        assert!(receiver.as_mut().poll(&mut cx).is_pending());
        assert!(state.move_next().is_none());
        assert_eq!(receiver.poll(&mut cx), Poll::Ready(Ok(42)));
    }

    #[test]
    fn a_stopped_coroutine_is_an_error() {
        let (sender, receiver) = output_channel();
        let mut state = State::new(async move {
            wait().await.unwrap();
            sender.send(42);
        });
        assert!(state.move_next().is_some());
        drop(state);
        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(pin!(receiver).poll(&mut cx), Poll::Ready(Err(_))));
    }
}
