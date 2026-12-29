//! Raw bindgen output for Lapiz's C API, `shared/capi/lapiz_c.h`, plus the crate's safe wrappers.
//!
//! Everything public here is `unsafe` and mirrors the C header one to one.
//! Prefer the typed API at the crate root, which calls the C functions only
//! through the private `safe` module.
#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(missing_docs)]
// The shim never looks inside the Rust types it holds pointers to.
#![allow(improper_ctypes)]

mod bindings {
    include!(concat!(env!("OUT_DIR"), "/qpm", "/bindings.rs"));
}

pub use bindings::*;

#[cfg(all(test, feature = "async"))]
pub(crate) mod fake;
pub(crate) mod safe;
