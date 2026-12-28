use std::{
    ffi::CStr,
    fmt::{self, Display, Formatter},
    ptr::NonNull,
};

use crate::lapiz_raw;

/// An error reported by Lapiz, usually the message of a C++ exception that the
/// shim caught (for example `std::invalid_argument` for a bad saber prefab).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Error {
    message: String,
}

impl Error {
    /// The message Lapiz reported.
    pub fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }

    /// Reads the shim's error for the last call on this thread.
    pub(crate) fn last() -> Self {
        // SAFETY: returns NULL or a NUL-terminated string that stays valid until
        // the next lapiz_* call on this thread; we copy it right away.
        let ptr = unsafe { lapiz_raw::lapiz_last_error() };
        let message = if ptr.is_null() {
            "unknown Lapiz error".to_owned()
        } else {
            unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
        };
        Self { message }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// Result type of fallible Lapiz calls.
pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) fn check(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(Error::last()) }
}

pub(crate) fn check_ptr<T>(ptr: *mut T) -> Result<NonNull<T>> {
    NonNull::new(ptr).ok_or_else(Error::last)
}
