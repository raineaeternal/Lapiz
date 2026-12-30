//! `.as_task()` for C# tasks.

use std::future::Future;

use bs_cordl::System::Threading::Tasks::{Task, Task_1, ValueTask, ValueTask_1};
use libil2cpp::{Argument, Gc, NonNullGc, RefType, Returned, SafePtr, Type};

use super::{CSharpTask, CSharpTaskResult};
use crate::Error;

/// Adds [`as_task`](Self::as_task) to C# tasks, so that Rust can await them.
///
/// Implemented for `Task` and `Task_1<T>` in a `Gc`, `NonNullGc` or `SafePtr`,
/// for `ValueTask` and `ValueTask_1<T>`, and for the `Result`s of those that
/// `bs_cordl` methods return. If the call itself failed, or returned null,
/// awaiting gives that error, so one `?` covers everything:
///
/// ```no_run
/// use lapiz_rs::{bs_cordl::System::Threading::Tasks::Task, task::TaskExt};
///
/// # async fn example() -> lapiz_rs::Result<()> {
/// Task::Delay_i32_2(500).as_task().await?;
/// let seven: i32 = Task::FromResult(7).as_task().await?;
/// # let _ = seven;
/// # Ok(())
/// # }
/// ```
///
/// As in C#, use a `ValueTask` only once: do not call `as_task` on a copy of
/// one that was already awaited.
pub trait TaskExt {
    /// The future returned by [`as_task`](Self::as_task). It can also be made
    /// from the error that prevented there being a task.
    type Future: Future + From<Error>;

    /// A future that completes when the C# task does.
    #[allow(clippy::wrong_self_convention)] // Takes pointers, which are cheap to move.
    fn as_task(self) -> Self::Future;
}

impl TaskExt for NonNullGc<Task> {
    type Future = CSharpTask;

    fn as_task(self) -> CSharpTask {
        CSharpTask::new(self)
    }
}

impl<T> TaskExt for NonNullGc<Task_1<T>>
where
    T: Type + Argument + Returned,
{
    type Future = CSharpTaskResult<T>;

    fn as_task(self) -> CSharpTaskResult<T> {
        CSharpTaskResult::new(self)
    }
}

/// For the nullable tasks that `bs_cordl` returns. Awaiting null is an error.
impl<T> TaskExt for Gc<T>
where
    NonNullGc<T>: TaskExt,
{
    type Future = <NonNullGc<T> as TaskExt>::Future;

    fn as_task(self) -> Self::Future {
        match NonNullGc::new(self) {
            Some(task) => task.as_task(),
            None => Error::new("the C# task is null").into(),
        }
    }
}

impl<T> TaskExt for SafePtr<T>
where
    T: RefType,
    NonNullGc<T>: TaskExt,
{
    type Future = <NonNullGc<T> as TaskExt>::Future;

    fn as_task(self) -> Self::Future {
        self.as_weak().as_task()
    }
}

// TODO: Support ValueTask and ValueTask_1<T> WITHOUT boxing, so that we can await them without allocating a Task.
impl TaskExt for ValueTask {
    type Future = CSharpTask;

    fn as_task(mut self) -> CSharpTask {
        self.AsTask().as_task()
    }
}

impl<T> TaskExt for ValueTask_1<T>
where
    T: Type + Argument + Returned,
{
    type Future = CSharpTaskResult<T>;

    fn as_task(mut self) -> CSharpTaskResult<T> {
        self.AsTask().as_task()
    }
}

/// What `bs_cordl` methods return.
impl<T> TaskExt for libil2cpp::Result<T>
where
    T: TaskExt,
{
    type Future = T::Future;

    fn as_task(self) -> T::Future {
        self.map_or_else(|e| Error::from(e).into(), T::as_task)
    }
}
