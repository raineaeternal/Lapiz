//! C# exceptions as errors, and the other way round.
//!
//! * An exception converts to an [`Error`], which [keeps it](Error::exception).
//! * [`IntoException`] is what an `Err` must be for a C# task to
//!   [fault](crate::task::IntoIl2CppTask) with it, or for Unity to log it when a
//!   [coroutine](crate::coroutine::StartCoroutine) ends.
//! * [`ExceptionType`] is a C# exception class, checked at compile time.

use std::{ops::Deref, ptr::NonNull};

use bs_cordl::{System::Exception, UnityEngine::Debug};
use libil2cpp::{Gc, Il2CppException, Il2CppString, NonNullGc, RefType, SafePtr};

use crate::{
    Error, Result,
    coroutine::ext::{Itself, Parent},
};

/// An error that C# can handle: what [`IntoIl2CppTask`](crate::task::IntoIl2CppTask)
/// faults with, and [`IntoIEnumerator`](crate::coroutine::IntoIEnumerator) logs.
///
/// Implemented for `System.Exception`, the classes derived from it and
/// [`Il2CppException`], in a `Gc`, `NonNullGc` or `SafePtr`. C# gets that same
/// object. A [`JoinHandle`](crate::task::JoinHandle) stores its output where the GC
/// cannot see it, so return a `SafePtr` or an [`Error`] there, not a `Gc`.
///
/// Also implemented for this crate's [`Error`], which gives the exception it was
/// made from, or else a new `System.Exception` with its message. And for a
/// `Result` of two exceptions, which is what the constructors in `bs_cordl`
/// return. For another Rust error, make an [`Error`] or choose an exception:
///
/// ```no_run
/// use lapiz_rs::{Error, task::IntoIl2CppTask};
///
/// # fn example() -> lapiz_rs::Result<()> {
/// let task = async { "7".parse::<i32>().map_err(|e| Error::new(e.to_string())) };
/// let task = task.into_il2cpp_task()?;
/// # let _ = task;
/// # Ok(())
/// # }
/// ```
///
/// The compiler infers `Via`, as for
/// [`TaskOutput`](crate::task::TaskOutput).
#[diagnostic::on_unimplemented(
    message = "C# cannot handle a `{Self}` as an error",
    label = "not a C# exception",
    note = "convert it with `map_err`, for example with `lapiz_rs::Error::new`"
)]
pub trait IntoException<Via> {
    /// The exception. May make one, so the thread must be attached to IL2CPP.
    fn into_exception(self) -> NonNullGc<Exception>;
}

/// A C# class that is `System.Exception` or, at compile time, derives from it.
/// `Via` is how, as for [`Yieldable`](crate::coroutine::Yieldable).
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a C# exception",
    label = "not derived from `System.Exception`"
)]
pub trait ExceptionType<Via>: RefType {}

impl ExceptionType<Itself> for Exception {}
/// libil2cpp's name for the same class.
impl ExceptionType<Itself> for Il2CppException {}
/// The generated classes dereference to their parent.
impl<T, Via> ExceptionType<Parent<Via>> for T
where
    T: RefType + Deref,
    T::Target: ExceptionType<Via>,
{
}

impl<T, Via> IntoException<Via> for NonNullGc<T>
where
    T: ExceptionType<Via>,
{
    fn into_exception(self) -> NonNullGc<Exception> {
        NonNull::from(self).cast::<Exception>().into()
    }
}

/// Null becomes an exception that says so.
impl<T, Via> IntoException<Via> for Gc<T>
where
    T: ExceptionType<Via>,
{
    fn into_exception(self) -> NonNullGc<Exception> {
        match NonNullGc::new(self) {
            Some(exception) => exception.into_exception(),
            None => Error::new("the C# exception is null").into_exception(),
        }
    }
}

impl<T, Via> IntoException<Via> for SafePtr<T>
where
    T: ExceptionType<Via>,
{
    fn into_exception(self) -> NonNullGc<Exception> {
        self.as_weak().into_exception()
    }
}

impl IntoException<Itself> for Error {
    fn into_exception(self) -> NonNullGc<Exception> {
        if let Some(exception) = self.exception() {
            return exception.as_weak();
        }
        let exception = Exception::New_Il2CppString1(Il2CppString::new(self.message()));
        // If making it fails, that gives an exception too.
        let exception = exception.unwrap_or_else(|e| e.get_pointer().cast::<Exception>().into());
        NonNullGc::new(exception).expect("a C# constructor returned null")
    }
}

/// Whichever of the two there is.
impl<T, E, Via, ErrorVia> IntoException<(Via, ErrorVia)> for Result<T, E>
where
    T: IntoException<Via>,
    E: IntoException<ErrorVia>,
{
    fn into_exception(self) -> NonNullGc<Exception> {
        self.map_or_else(E::into_exception, T::into_exception)
    }
}

/// For the exceptions that `bs_cordl` calls return.
impl From<Gc<Il2CppException>> for Error {
    fn from(e: Gc<Il2CppException>) -> Self {
        // Root it first: making the message calls C#, which may run the GC.
        let exception = NonNullGc::new(e).map(|e| SafePtr::new(e.into_exception()));
        let error = Self::new(e.to_string());
        match exception {
            Some(exception) => error.with_exception(exception),
            None => error,
        }
    }
}

/// What Unity does with an exception that a coroutine throws. Logging is all
/// this can do, so if that fails too, there is nobody left to tell.
pub(crate) fn log(e: NonNullGc<Exception>) {
    let _ = Debug::LogException_Exception0(e.into());
}

#[cfg(test)]
mod tests {
    use crate::{Error, Result};

    #[test]
    fn errors_can_move_between_threads() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<Error>();
    }

    /// Only needs to compile: tests have no il2cpp objects.
    #[allow(dead_code)]
    fn cordl_errors_convert() -> Result<i32> {
        use bs_cordl::System::Threading::Tasks::Task;
        let mut task = Task::Delay_i32_2(1)?;
        Ok(task.get_Id()?)
    }
}
