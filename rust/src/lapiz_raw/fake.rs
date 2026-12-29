//! Lapiz's task queue and frame steps for tests on a PC, which has no
//! `liblapiz.so`. They behave like `src/utilities/TaskQueue.cpp`.

use std::{cell::RefCell, mem, ptr::NonNull, sync::Mutex};

use super::{LapizFrameMoment, LapizRunnable, LapizTaskQueue};

struct Work(LapizRunnable);

// SAFETY: the C API lets any thread push, run or drop it.
unsafe impl Send for Work {}

impl Work {
    fn run(self) {
        let raw = mem::ManuallyDrop::new(self);
        // SAFETY: runs or drops only once, as the C API says.
        unsafe { raw.0.run.unwrap()(raw.0.user_data) }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        // SAFETY: as in `run`.
        unsafe { self.0.drop.unwrap()(self.0.user_data) }
    }
}

type Queue = Mutex<Option<Vec<Work>>>;

// Already const; the lint misfires on Android's thread_local expansion.
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static WOKEN: RefCell<Option<Vec<Work>>> = const { RefCell::new(None) };
    /// Per test, as each runs on its own thread.
    #[allow(clippy::missing_const_for_thread_local)]
    static WAITING: RefCell<Vec<(LapizFrameMoment, Work)>> = const { RefCell::new(Vec::new()) };
}

pub fn queue_new() -> NonNull<LapizTaskQueue> {
    let queue: Box<Queue> = Box::new(Mutex::new(Some(Vec::new())));
    NonNull::from(Box::leak(queue)).cast()
}

fn queue<'a>(queue: NonNull<LapizTaskQueue>) -> &'a Queue {
    // SAFETY: comes from `queue_new`, and tests keep it alive.
    unsafe { queue.cast().as_ref() }
}

pub fn queue_run(handle: NonNull<LapizTaskQueue>) {
    let ready = queue(handle).lock().unwrap().as_mut().map(mem::take);
    ready.into_iter().flatten().for_each(Work::run);
}

pub fn queue_close(handle: NonNull<LapizTaskQueue>) {
    let ready = queue(handle).lock().unwrap().take();
    drop(ready);
}

/// Unity reaches `moment`.
pub fn frame_run(moment: LapizFrameMoment) {
    let (now, later) = WAITING.take().into_iter().partition(|(m, _)| *m == moment);
    WAITING.set(later);
    let now: Vec<_> = now;
    WOKEN.set(Some(Vec::new()));
    now.into_iter().for_each(|(_, work)| work.run());
    WOKEN.take().into_iter().flatten().for_each(Work::run);
}

#[unsafe(no_mangle)]
extern "C" fn lapiz_task_queue_push(handle: *const LapizTaskQueue, runnable: LapizRunnable) {
    let work = Work(runnable);
    let mut ready = queue(NonNull::new(handle.cast_mut()).unwrap()).lock().unwrap();
    let rejected = match &mut *ready {
        Some(ready) => {
            WOKEN.with_borrow_mut(|woken| woken.as_mut().unwrap_or(ready).push(work));
            None
        }
        None => Some(work),
    };
    // Dropping work can push more, which locks the queue again.
    drop(ready);
    drop(rejected);
}

#[unsafe(no_mangle)]
extern "C" fn lapiz_task_queue_free(handle: *mut LapizTaskQueue) {
    // SAFETY: comes from `queue_new`, and is freed once.
    drop(unsafe { Box::from_raw(handle.cast::<Queue>()) });
}

#[unsafe(no_mangle)]
extern "C" fn lapiz_last_error() -> *const std::ffi::c_char {
    std::ptr::null()
}

#[unsafe(no_mangle)]
extern "C" fn lapiz_frame_wait(moment: LapizFrameMoment, runnable: LapizRunnable) -> bool {
    WAITING.with_borrow_mut(|waiting| waiting.push((moment, Work(runnable))));
    true
}
