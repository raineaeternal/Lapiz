use std::{
    fmt::{self, Display, Formatter},
    hash::{Hash, Hasher},
    ptr::NonNull,
};

use bs_cordl::System::Exception;
use libil2cpp::{Gc, Il2CppException, NonNullGc, SafePtr};

use crate::lapiz_raw;

/// An error reported by Lapiz, usually the message of a C++ exception that the
/// shim caught (for example `std::invalid_argument` for a bad saber prefab), or
/// a C# exception.
///
/// The exceptions that `bs_cordl` calls return convert to this with `?`. Two
/// errors are equal if they have the same message and the same exception object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    message: String,
    /// Rooted, because errors are kept where the GC cannot see them.
    exception: Option<SafePtr<Exception>>,
}

impl Error {
    /// The message Lapiz reported.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The C# exception this was made from, if any.
    pub fn exception(&self) -> Option<&SafePtr<Exception>> {
        self.exception.as_ref()
    }

    /// An error of your own, for example from another Rust error's text. In C# it
    /// becomes a `System.Exception` with this message.
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), exception: None }
    }

    pub fn new_exception(message: impl Into<String>, exception: impl Into<SafePtr<Exception>>) -> Self {
        Self { message: message.into(), exception: Some(exception.into()) }
    }

    pub fn with_exception(self, exception: SafePtr<Exception>) -> Self {
        Self { exception: Some(exception), ..self }
    }

    /// Reads the shim's error for the last call on this thread.
    pub(crate) fn last() -> Self {
        Self::new(lapiz_raw::safe::last_error_message())
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// With the exception's message, and the exception itself.
impl From<Gc<Il2CppException>> for Error {
    fn from(e: Gc<Il2CppException>) -> Self {
        let Some(exception) = e.as_nonnull() else {
            return Self::new("the C# exception is null");
        };
        // Root it first: making the message calls C#, which may run the GC. It is the
        // same class, by libil2cpp's name.
        let object = NonNullGc::from(NonNull::from(exception).cast::<Exception>());
        let rooted = SafePtr::new(object);
        Self::new_exception(exception.to_string(), rooted)
    }
}

/// Only the message: equal errors have equal messages.
impl Hash for Error {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.message.hash(state);
    }
}

/// Result type of fallible Lapiz calls.
pub type Result<T, E = Error> = std::result::Result<T, E>;
