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
//! C#'s UniTask works the same way. If another mod replaces the player loop with a copy
//! that lacks these steps, Lapiz adds them again when the game loads its next scene, or
//! within about a second if there is a [`MainThreadScopedExecutor`](super::MainThreadScopedExecutor).

use std::{ffi::c_void, future::poll_fn, sync::Arc};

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
/// Fails before the game has its App container, or if Lapiz could not add its steps.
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
    // SAFETY, for both: Lapiz passes the pointer from `Arc::into_raw`, and calls only
    // one of them, once.
    unsafe extern "C" fn finish(signal: *mut c_void) {
        unsafe { Arc::from_raw(signal.cast_const().cast::<Signal>()) }.finish();
    }
    unsafe extern "C" fn drop_signal(signal: *mut c_void) {
        drop(unsafe { Arc::from_raw(signal.cast_const().cast::<Signal>()) });
    }
    let signal = Arc::new(Signal::default());
    let runnable = raw::LapizRunnable {
        run: Some(finish),
        drop: Some(drop_signal),
        user_data: Arc::into_raw(Arc::clone(&signal)).cast_mut().cast(),
    };
    raw::safe::frame_wait(moment, runnable)?;
    poll_fn(|cx| signal.poll(cx)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::wait_for_end_of_frame;
    use crate::{
        coroutine::yield_now,
        lapiz_raw::{LAPIZ_FRAME_END, LAPIZ_FRAME_FIXED_UPDATE, fake::frame_run},
        task::{UnityExecutor, wait_for_fixed_update},
    };

    #[test]
    fn tasks_continue_inside_the_step() {
        let executor = UnityExecutor::for_test();
        let progress = Arc::new(AtomicUsize::new(0));
        let counter = progress.clone();
        drop(executor.spawn(async move {
            wait_for_end_of_frame().await.unwrap();
            counter.store(1, Ordering::Relaxed);
            wait_for_end_of_frame().await.unwrap();
            counter.store(2, Ordering::Relaxed);
            yield_now().await;
            counter.store(3, Ordering::Relaxed);
        }));
        let progress = || progress.load(Ordering::Relaxed);

        executor.run_frame();
        assert_eq!(progress(), 0);
        frame_run(LAPIZ_FRAME_END);
        assert_eq!(progress(), 1, "must not wait for the next frame, or run twice");
        executor.run_frame();
        assert_eq!(progress(), 1);
        frame_run(LAPIZ_FRAME_END);
        assert_eq!(progress(), 2, "other waits are for the next frame");
        executor.run_frame();
        assert_eq!(progress(), 3);
    }

    #[test]
    fn a_step_leaves_other_tasks_for_the_next_frame() {
        let executor = UnityExecutor::for_test();
        let waiting = executor.spawn(wait_for_end_of_frame());
        executor.run_frame();
        let other = executor.spawn(async {});
        frame_run(LAPIZ_FRAME_END);
        assert!(waiting.is_finished());
        assert!(!other.is_finished());
        executor.run_frame();
        assert!(other.is_finished());
    }

    #[test]
    fn each_moment_has_its_own_waits() {
        let executor = UnityExecutor::for_test();
        let end = executor.spawn(wait_for_end_of_frame());
        let fixed = executor.spawn(wait_for_fixed_update());
        executor.run_frame();
        frame_run(LAPIZ_FRAME_FIXED_UPDATE);
        assert!(fixed.is_finished());
        assert!(!end.is_finished());
        frame_run(LAPIZ_FRAME_END);
        assert!(end.is_finished());
    }

    #[test]
    fn cancelled_waits_are_dropped() {
        let executor = UnityExecutor::for_test();
        let handle = executor.spawn(wait_for_end_of_frame());
        executor.run_frame();
        handle.cancel();
        frame_run(LAPIZ_FRAME_END);
        executor.run_frame();
    }
}
