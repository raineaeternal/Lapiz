//! Waits for moments within a frame, without a coroutine.
//!
//! Unity runs each frame as a list of steps, the player loop. This adds two steps
//! of its own, which poll the tasks that wait for that moment:
//!
//! ```text
//!  ├─ physics ─┬─ update ─────── render ─┬─ present ─┤ next frame
//!              │      │                  │
//!     fixed_update  executor's tick   end_of_frame
//! ```
//!
//! C#'s UniTask works the same way. The player loop belongs to the whole game, so
//! another mod can replace it with a copy that lacks these steps. The executor's
//! tick notices when `end_of_frame` stops running, and adds them again.

use std::{
    future::poll_fn,
    mem,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
};

use super::executor;
use crate::{Error, Result, lapiz_raw as raw, signal::Signal};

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
/// Fails if this mod has never [installed](super::UnityExecutor::install) an
/// executor, which is what sets this up. The first wait may take a frame longer.
/// In a coroutine, use
/// [`coroutine::wait_for_end_of_frame`](crate::coroutine::wait_for_end_of_frame).
pub async fn wait_for_end_of_frame() -> Result<()> {
    require_installed()?;
    END_OF_FRAME.wait().await;
    Ok(())
}

/// Waits until the next physics step has run, like C#'s
/// `yield return new WaitForFixedUpdate()`.
///
/// Otherwise the same as [`wait_for_end_of_frame`]. A frame can have several
/// physics steps or none, and there are none while `Time.timeScale` is 0.
pub async fn wait_for_fixed_update() -> Result<()> {
    require_installed()?;
    FIXED_UPDATE.wait().await;
    Ok(())
}

/// Adds the steps to the player loop. If that fails, the waits give the error.
/// Main thread only.
pub(super) fn install() {
    extern "C" fn fixed_update() {
        FIXED_UPDATE.run();
    }
    extern "C" fn end_of_frame() {
        TICKS.store(0, Ordering::Relaxed);
        END_OF_FRAME.run();
    }
    let result = raw::safe::player_loop_install(fixed_update, end_of_frame);
    *INSTALLED.lock().unwrap() = Some(result);
}

/// Adds the steps again if they are gone. Executors call this once per frame.
pub(super) fn check() {
    if TICKS.fetch_add(1, Ordering::Relaxed) >= MAX_TICKS {
        TICKS.store(0, Ordering::Relaxed);
        install();
    }
}

/// Runs after each physics step.
static FIXED_UPDATE: Step = Step::new();
/// Runs once the frame is rendered.
static END_OF_FRAME: Step = Step::new();

/// The result of the last [`install`], if any.
static INSTALLED: Mutex<Option<Result<()>>> = Mutex::new(None);

/// Executor ticks since the last end of a frame. Normally one per executor.
static TICKS: AtomicU32 = AtomicU32::new(0);

/// More than there are executors, so that this only triggers when the steps are
/// gone. Looking for them is slow, so do not do it every frame.
const MAX_TICKS: u32 = 60;

fn require_installed() -> Result<()> {
    let installed = INSTALLED.lock().unwrap().clone();
    installed.unwrap_or_else(|| {
        Err(Error::new("waiting for a moment in the frame needs `UnityExecutor::install` first"))
    })
}

/// A moment in the frame, and who waits for it.
struct Step(Mutex<Vec<Arc<Signal>>>);

impl Step {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// Adds a signal to the list and waits for it. The next [`run`](Self::run)
    /// finishes it.
    async fn wait(&self) {
        let signal = Arc::new(Signal::default());
        self.0.lock().unwrap().push(Arc::clone(&signal));
        poll_fn(|cx| signal.poll(cx)).await;
    }

    /// Runs the tasks that were waiting. If they wait again, that is for the next
    /// time.
    fn run(&self) {
        let waiting = mem::take(&mut *self.0.lock().unwrap());
        if !waiting.is_empty() {
            executor::run_woken(|| waiting.iter().for_each(|signal| signal.finish()));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::Step;
    use crate::{coroutine::yield_now, task::UnityExecutor};

    #[test]
    fn tasks_continue_inside_the_step() {
        static STEP: Step = Step::new();
        let executor = UnityExecutor::for_test();
        let progress = Arc::new(AtomicUsize::new(0));
        let counter = progress.clone();
        drop(executor.spawn(async move {
            STEP.wait().await;
            counter.store(1, Ordering::Relaxed);
            STEP.wait().await;
            counter.store(2, Ordering::Relaxed);
            yield_now().await;
            counter.store(3, Ordering::Relaxed);
        }));
        let progress = || progress.load(Ordering::Relaxed);

        executor.run_frame();
        assert_eq!(progress(), 0);
        STEP.run();
        assert_eq!(progress(), 1, "must not wait for the next frame, or run twice");
        executor.run_frame();
        assert_eq!(progress(), 1);
        STEP.run();
        assert_eq!(progress(), 2, "other waits are for the next frame");
        executor.run_frame();
        assert_eq!(progress(), 3);
    }

    #[test]
    fn a_step_leaves_other_tasks_for_the_next_frame() {
        static STEP: Step = Step::new();
        let executor = UnityExecutor::for_test();
        let waiting = executor.spawn(STEP.wait());
        executor.run_frame();
        let other = executor.spawn(async {});
        STEP.run();
        assert!(waiting.is_finished());
        assert!(!other.is_finished());
        executor.run_frame();
        assert!(other.is_finished());
    }

    #[test]
    fn cancelled_waits_are_dropped() {
        static STEP: Step = Step::new();
        let executor = UnityExecutor::for_test();
        let handle = executor.spawn(STEP.wait());
        executor.run_frame();
        handle.cancel();
        STEP.run();
        assert!(STEP.0.lock().unwrap().is_empty());
        executor.run_frame();
    }
}
