//! Waits for moments within a frame, without a coroutine.
//!
//! Unity runs each frame as a list of steps, the player loop. Lapiz adds steps of
//! its own, shared by all mods. Two of them poll the tasks that wait for that moment, and
//! one runs the [`UnityMainThreadExecutor`](super::UnityMainThreadExecutor):
//!
//! ```text
//!  ├─ physics ─┬─ update ─────── render ─┬─ present ─┤ next frame
//!              │      │                  │
//!     fixed_update   executors      end_of_frame
//! ```
//!
//! C#'s UniTask works the same way.

use std::{future::poll_fn, sync::Arc};

use crate::{Result, lapiz_raw as raw, signal::Signal};

/// Waits until Unity has rendered the current frame, just before it is shown. Use
/// it to read the screen.
///
/// A [`UnityExecutor`](super::UnityExecutor) task continues at that moment, not
/// on the next frame, so it can do what a coroutine does after C#'s
/// `yield return new WaitForEndOfFrame()`. It needs no game object, and any number
/// of these waits can run at once. If the task awaits something else, such as a
/// join handle whose task waits for this, it continues on the next frame.
///
/// On another runtime this works too, but the frame does not wait for it.
///
/// Fails if Lapiz could not add its steps to the player loop.
/// In a coroutine, use
/// [`coroutine::wait_for_end_of_frame`](crate::coroutine::wait_for_end_of_frame).
pub async fn wait_for_end_of_frame() -> Result<()> {
    wait(raw::LAPIZ_FRAME_END).await
}

/// Waits until the next physics step has run, like C#'s
/// `yield return new WaitForFixedUpdate()`.
///
/// Otherwise the same as [`wait_for_end_of_frame`]. A frame can have several
/// physics steps or none, and there are none while `Time.timeScale` is 0.
pub async fn wait_for_fixed_update() -> Result<()> {
    wait(raw::LAPIZ_FRAME_FIXED_UPDATE).await
}

async fn wait(moment: raw::LapizFrameMoment) -> Result<()> {
    let signal = Arc::new(Signal::default());
    raw::safe::frame_wait(moment, signal.finisher())?;
    poll_fn(|cx| signal.poll(cx)).await;
    Ok(())
}
