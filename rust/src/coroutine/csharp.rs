//! The future that waits for something a C# coroutine can yield.

use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use libil2cpp::{Il2CppObject, NonNullGc, SafePtr};

use super::{Yieldable, enumerator};
use crate::{Error, Result, signal::Signal};

/// A [`Future`] over something a C# coroutine can wait for. Made by
/// [`CoroutineExt::as_coroutine`](super::CoroutineExt::as_coroutine).
///
/// When first polled, it makes the C# coroutine that is polling it yield the
/// object. It completes when Unity continues that coroutine.
#[derive(Debug)]
#[must_use = "futures do nothing unless awaited"]
pub struct CSharpCoroutine {
    /// Rooted, so the GC cannot free the object before it is yielded. `Err` if
    /// there is nothing to wait for.
    instruction: Result<SafePtr<Il2CppObject>>,
    /// `None` until the coroutine yields the object.
    signal: Option<Arc<Signal>>,
}

impl CSharpCoroutine {
    /// Wraps what a C# coroutine can wait for. For a nullable `Gc`, use
    /// [`CoroutineExt::as_coroutine`](super::CoroutineExt::as_coroutine).
    pub fn new<T, Via>(mut instruction: NonNullGc<T>) -> Self
    where
        T: Yieldable<Via>,
    {
        Self { instruction: Ok(SafePtr::new(instruction.as_object_mut())), signal: None }
    }
}

/// A future that fails with the error, for when there is nothing to await.
impl From<Error> for CSharpCoroutine {
    fn from(e: Error) -> Self {
        Self { instruction: Err(e), signal: None }
    }
}

impl Future for CSharpCoroutine {
    type Output = Result<()>;

    /// The first poll yields the object to Unity. Later ones wait for the signal that
    /// `State::move_next` sets when Unity continues the coroutine.
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let instruction = this.instruction.as_ref().map_err(Clone::clone)?;
        if let Some(signal) = &this.signal {
            return signal.poll(cx).map(Ok);
        }
        let signal = enumerator::yield_return(Some(instruction.clone()))?;
        this.signal.insert(signal).poll(cx).map(Ok)
    }
}
