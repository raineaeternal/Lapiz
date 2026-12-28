//! Raw bindgen output for Lapiz's C API, `shared/capi/lapiz_c.h`.
//!
//! Everything here is `unsafe` and mirrors the C header one to one. Prefer the
//! safe wrappers at the crate root.
#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(missing_docs)]

include!(concat!(env!("OUT_DIR"), "/qpm", "/bindings.rs"));
