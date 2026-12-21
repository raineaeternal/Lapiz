use std::{
    fmt::{self, Display, Formatter},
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
        Self { message: lapiz_raw::safe::last_error_message() }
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
