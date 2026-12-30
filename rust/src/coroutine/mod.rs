//! Unity coroutines as `async fn`s.
//!
//! [`start_coroutine`](StartCoroutine::start_coroutine) runs a future as a
//! coroutine of a `MonoBehaviour` that you choose. Inside it, `.await` does what
//! `yield return` does in C#:
//!
//! * [`yield_now`] waits for the next frame.
//! * [`wait_for_end_of_frame`], [`wait_for_fixed_update`] and
//!   [`wait_for_seconds`] are Unity's yield instructions.
//! * [`CoroutineExt::as_coroutine`] waits for anything else that a C# coroutine
//!   can yield, including other coroutines.
//! * Any other future works too, such as a [`JoinHandle`](crate::task::JoinHandle)
//!   or a C# `Task`. It is polled once per frame at most.
//!
//! A coroutine and a [`UnityExecutor`](crate::task::UnityExecutor) task can wait
//! for each other. A coroutine awaits the task's join handle, and a task awaits
//! [`run_coroutine`](StartCoroutine::run_coroutine). For the end of a frame or a
//! physics step, a task needs no coroutine: see
//! [`task::wait_for_end_of_frame`](crate::task::wait_for_end_of_frame).
//!
//! To pass a coroutine to C# instead of starting it, use
//! [`into_ienumerator`](IntoIEnumerator::into_ienumerator).
//!
//! # `async fn` or C# coroutine
//!
//! Both are functions that the compiler turns into a state machine, which stops
//! at each `.await` or `yield return` and continues from there. An `async fn`
//! can therefore do what a coroutine does:
//!
//! ```csharp
//! IEnumerator Blink(Light light) {
//!     light.enabled = false;
//!     yield return new WaitForSeconds(0.5f);
//!     light.enabled = true;
//! }
//! ```
//!
//! ```no_run
//! use lapiz_rs::{Result, coroutine};
//!
//! # struct Light;
//! # impl Light { fn set_enabled(&self, _: bool) {} }
//! async fn blink(light: Light) -> Result<()> {
//!     light.set_enabled(false);
//!     coroutine::wait_for_seconds(0.5).await?;
//!     light.set_enabled(true);
//!     Ok(())
//! }
//! ```
//!
//! An `async fn` does not decide who runs it. That is up to the caller:
//!
//! | | C# coroutine | `async fn`, by `start_coroutine` | `async fn`, by [`UnityExecutor::spawn`](crate::task::UnityExecutor::spawn) |
//! | --- | --- | --- | --- |
//! | Starts | at once | at once | on the next frame |
//! | Continues when | Unity calls `MoveNext` | Unity calls `MoveNext` | its `Waker` was called, on the next frame |
//! | Can wait for | what Unity knows | that, and any [`Future`] | any [`Future`], and the moments in [`task`](crate::task). Other instructions through `run_coroutine` |
//! | Lives as long as | its game object is active | its game object is active | the Zenject container |
//! | Stopped by | `StopCoroutine` | `StopCoroutine` | [`JoinHandle::cancel`](crate::task::JoinHandle::cancel) |
//! | Returns | nothing | nothing; errors are logged. With `run_coroutine`, any value | any value, to who awaits it |
//! | Objects in local variables | kept alive by the GC | need a [`SafePtr`](libil2cpp::SafePtr) across an `.await` | need a [`SafePtr`](libil2cpp::SafePtr) across an `.await` |

use std::{future::poll_fn, mem, task::Poll};

use bs_cordl::UnityEngine::{WaitForEndOfFrame, WaitForFixedUpdate, WaitForSeconds};

use crate::Result;

mod csharp;
mod ext;
mod ienumerator;
mod output;
mod start;
pub(crate) mod state;

pub use csharp::CSharpCoroutine;
pub use ext::{CoroutineExt, Yieldable};
pub use ienumerator::{CoroutineOutput, IntoIEnumerator};
pub use start::StartCoroutine;

use state::require_coroutine;

/// Waits for the next frame: C#'s `yield return null`.
///
/// Unlike the other waits here, this also works in a
/// [`UnityExecutor`](crate::task::UnityExecutor) task. On another runtime, it
/// lets that runtime's other tasks run.
pub async fn yield_now() {
    let mut yielded = false;
    poll_fn(|cx| {
        if mem::replace(&mut yielded, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

/// Waits until Unity has rendered the current frame, just before it is shown:
/// C#'s `yield return new WaitForEndOfFrame()`. Use it to read the screen.
///
/// Only for coroutines; see [`CoroutineExt`]. In a task, use
/// [`task::wait_for_end_of_frame`](crate::task::wait_for_end_of_frame).
pub async fn wait_for_end_of_frame() -> Result<()> {
    require_coroutine()?;
    WaitForEndOfFrame::New().as_coroutine().await
}

/// Waits until the next physics step has run: C#'s
/// `yield return new WaitForFixedUpdate()`.
///
/// Only for coroutines; see [`CoroutineExt`]. In a task, use
/// [`task::wait_for_fixed_update`](crate::task::wait_for_fixed_update).
pub async fn wait_for_fixed_update() -> Result<()> {
    require_coroutine()?;
    WaitForFixedUpdate::New().as_coroutine().await
}

/// Waits for `seconds` of game time: C#'s `yield return new WaitForSeconds()`.
///
/// Game time follows `Time.timeScale`, so this stops while the game is paused
/// that way. For real time, prefer your runtime's timer, or
/// [`sleep`](crate::task::sleep). Only for coroutines; see [`CoroutineExt`].
pub async fn wait_for_seconds(seconds: f32) -> Result<()> {
    require_coroutine()?;
    WaitForSeconds::New(seconds).as_coroutine().await
}
