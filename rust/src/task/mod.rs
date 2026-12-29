//! Async Rust on the Unity main thread, and C# `Task`s as Rust futures.
//!
//! * [`UnityExecutor`] runs futures on the main thread. It is bound into a Zenject
//!   container, which polls it every frame and cancels its tasks when disposed.
//!   Reach it by resolving it from a container, or by injecting a
//!   [`MainThreadExecutor`] into an affinity hook.
//! * [`TaskExt::as_task`] turns a C# `Task` or `ValueTask`, with or without a
//!   result, into a future: `task.as_task().await?`. C# wakes it when the task completes, so it works
//!   on any runtime.
//! * [`IntoIl2CppTask::into_il2cpp_task`] turns a future into a C# `Task`, for C#
//!   to await.
//! * `tokio_builder` (feature `tokio`) builds a Tokio runtime whose threads may
//!   call IL2CPP. `TokioBuilderExt::il2cpp_threads` does the same for your own
//!   builder.
//!
//! To wait for a frame, use [`yield_now`](crate::coroutine::yield_now), and for a
//! moment in a frame [`wait_for_end_of_frame`] or [`wait_for_fixed_update`]. For
//! anything else a Unity coroutine can wait for, see
//! [`coroutine`](crate::coroutine).
//!
//! ```no_run
//! use std::time::Duration;
//! use lapiz_rs::{Location, ModInfo, Zenjector, task::{self, UnityExecutor}};
//!
//! let mod_info = ModInfo::new("my-mod".into(), "0.1.0".into(), 0);
//! Zenjector::get(&mod_info)?.install(Location::APP, |container| {
//!     let main = UnityExecutor::install(container).expect("no main-thread executor");
//!     main.spawn(async {
//!         task::sleep(Duration::from_secs(2)).await?;
//!         // Still on the main thread, two seconds later. With Tokio, prefer
//!         // its timers: see `task::sleep`.
//!         Ok::<_, lapiz_rs::Error>(())
//!     });
//! })?;
//! # Ok::<_, lapiz_rs::Error>(())
//! ```
//!
//! # Other runtimes
//!
//! Calls into IL2CPP have overhead, so use Rust for what Rust can do. In
//! particular, prefer your runtime's timers and I/O over C#'s, including
//! [`sleep`].
//!
//! Nothing here depends on which runtime polls it. An [`UnityExecutor`] task can
//! await another runtime's join handle, and code on another runtime can await
//! [`UnityExecutor::run`].
//!
//! Threads that call IL2CPP must be attached to it, and that includes polling
//! a [`CSharpTask`]. Unity's threads and those from `tokio_builder` already
//! are; for others, use [`libil2cpp::thread::attach`]. Most Unity APIs also
//! require the main thread, whether or not the calling thread is attached.
//!
//! A [`Gc`](libil2cpp::Gc) can be null, and does not keep its object alive. To
//! hold an object across an `.await`, use [`SafePtr`](libil2cpp::SafePtr),
//! which does and is never null.

pub(crate) mod csharp;
pub(crate) mod executor;
mod ext;
mod player_loop;
mod promise;
#[cfg(feature = "tokio")]
mod tokio;

pub use csharp::{CSharpTask, CSharpTaskResult, sleep};
pub use executor::{JoinHandle, MainThreadExecutor, UnityExecutor};
pub use ext::TaskExt;
pub use player_loop::{wait_for_end_of_frame, wait_for_fixed_update};
pub use promise::{IntoIl2CppTask, TaskOutput};

#[cfg(feature = "tokio")]
pub use tokio::{TokioBuilderExt, tokio_builder};
