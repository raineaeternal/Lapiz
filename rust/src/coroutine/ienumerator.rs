//! Rust futures as C# `IEnumerator`s.

use std::future::Future;

use bs_cordl::System::{Collections::IEnumerator, Exception};
use libil2cpp::{Il2CppObject, NonNullGc};

use super::state::State;
use crate::{
    Result,
    class::Itself,
    exception::{self, IntoException},
    lapiz_raw as raw,
};

/// Adds [`into_ienumerator`](Self::into_ienumerator) to futures, to pass them to
/// C# code that takes a coroutine. To start one yourself, use
/// [`start_coroutine`](StartCoroutine::start_coroutine).
///
/// Implemented for futures whose output is `()`, or a `Result` of that with a C#
/// [exception](IntoException) or an [`Error`](crate::Error). A coroutine cannot return a value: for that, use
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
