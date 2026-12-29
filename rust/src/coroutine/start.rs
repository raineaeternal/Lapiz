//! Starting coroutines from Rust.

use std::future::Future;

use bs_cordl::UnityEngine::{Coroutine, MonoBehaviour};
use libil2cpp::{Gc, NonNullGc};

use super::{IntoIEnumerator, output::output_channel};
use crate::{Error, Result};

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
