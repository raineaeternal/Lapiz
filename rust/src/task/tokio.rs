use ::tokio::runtime::Builder;

/// Lets a Tokio runtime's threads call IL2CPP.
pub trait TokioBuilderExt {
    /// Attaches each thread the runtime starts to IL2CPP, and detaches it when
    /// it stops.
    ///
    /// This uses the builder's `on_thread_start` and `on_thread_stop`, which
    /// hold one callback each: setting either one afterwards replaces the
    /// attaching. A thread that calls `block_on` is not started by the runtime,
    /// so it is not attached.
    ///
    /// Build the runtime once IL2CPP has started, for example in `late_load`.
    ///
    /// ```no_run
    /// use lapiz_rs::task::TokioBuilderExt;
    ///
    /// let tokio = tokio::runtime::Builder::new_multi_thread()
    ///     .worker_threads(2)
    ///     .enable_all()
    ///     .il2cpp_threads()
    ///     .build()?;
    /// # Ok::<_, std::io::Error>(())
    /// ```
    fn il2cpp_threads(&mut self) -> &mut Self;
}

impl TokioBuilderExt for Builder {
    fn il2cpp_threads(&mut self) -> &mut Self {
        self.on_thread_start(il2cpp::attach).on_thread_stop(il2cpp::detach)
    }
}

/// A builder for a multi-threaded Tokio runtime whose threads are attached to
/// IL2CPP. To configure your own builder, use
/// [`il2cpp_threads`](TokioBuilderExt::il2cpp_threads).
///
/// Tasks on it may await a [`CSharpTask`](super::CSharpTask) or call C# that is
/// not tied to the main thread. Use [`UnityExecutor::run`](super::UnityExecutor::run) for
/// Unity APIs.
///
/// Build it once IL2CPP has started, for example in `late_load`. Setting your
/// own `on_thread_start` or `on_thread_stop` replaces the attaching.
///
/// ```no_run
/// use lapiz_rs::{Location, ModInfo, Zenjector, task::{self, UnityExecutor}};
///
/// let tokio = task::tokio_builder().worker_threads(2).build()?;
///
/// // The callback lives as long as the game, and so does the runtime it owns.
/// let mod_info = ModInfo::new("my-mod".into(), "0.1.0".into(), 0);
/// Zenjector::get(&mod_info)?.install(Location::APP, move |container| {
///     let main = UnityExecutor::install(container).expect("no main-thread executor");
///
///     // From the main thread to Tokio and back.
///     let sum = tokio.spawn(async { 40 + 2 });
///     main.spawn(async move { sum.await.unwrap() });
///
///     // From Tokio to the main thread and back.
///     let handle = main.clone();
///     tokio.spawn(async move { handle.run(async { /* touch Unity objects */ }).await });
/// })?;
/// # Ok::<_, Box<dyn std::error::Error>>(())
/// ```
pub fn tokio_builder() -> Builder {
    let mut builder = Builder::new_multi_thread();
    builder.thread_name("lapiz-rs-tokio").enable_all().il2cpp_threads();
    builder
}

mod il2cpp {
    use std::mem;

    use libil2cpp::{raw, thread};

    /// Runs on each new Tokio thread, before its first task.
    pub fn attach() {
        // Unit tests have no IL2CPP to attach to.
        if cfg!(test) {
            return;
        }
        // SAFETY: this is the thread's only guard. `detach` does its job, as a
        // guard cannot be passed from one callback to the other.
        mem::forget(unsafe { thread::attach() });
    }

    /// Runs on each Tokio thread as it stops.
    pub fn detach() {
        if cfg!(test) {
            return;
        }
        // SAFETY: the runtime started this thread and `attach` attached it, so
        // nothing else relies on it staying attached. It has no tasks left.
        unsafe {
            if let Some(thread) = raw::thread_current() {
                raw::thread_detach(thread);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tokio_builder;
    use crate::task::UnityExecutor;

    #[test]
    fn main_thread_task_awaits_tokio() {
        let (main, tokio) = (UnityExecutor::for_test(), tokio_builder().build().unwrap());
        let job = tokio.spawn(async { 42 });
        assert_eq!(main.run_until(main.run(async { job.await.unwrap() })), Ok(42));
    }

    #[test]
    fn tokio_task_awaits_the_main_thread() {
        let (main, tokio) = (UnityExecutor::for_test(), tokio_builder().build().unwrap());
        let handle = main.clone();
        let job = tokio.spawn(async move { handle.run(async { 7 }).await });
        assert_eq!(main.run_until(job).unwrap(), Ok(7));
    }
}
