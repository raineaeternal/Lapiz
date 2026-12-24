//! [`CoroutineExt`], and the types it accepts.

use std::{marker::PhantomData, ops::Deref};

use bs_cordl::{System::Collections::IEnumerator, UnityEngine::YieldInstruction};
use libil2cpp::{Gc, Il2CppObject, NonNullGc, RefType, SafePtr};

use super::CSharpCoroutine;
use crate::Error;

/// Adds [`as_coroutine`](Self::as_coroutine) to what a C# coroutine can
/// `yield return`: a `YieldInstruction` (which includes `AsyncOperation` and
/// `Coroutine`), a `CustomYieldInstruction`, or another coroutine's
/// `IEnumerator`.
///
/// Implemented for objects in a `Gc`, `NonNullGc` or `SafePtr`, and for the
/// `Result`s of those that `bs_cordl` methods return. If the call failed, or
/// the object is null, awaiting gives an error:
///
/// ```no_run
/// use lapiz_rs::{
///     bs_cordl::System::Collections::IEnumerator, coroutine::CoroutineExt, libil2cpp::Gc,
/// };
///
/// // Runs a coroutine of the game to its end.
/// # async fn example(coroutine: Gc<IEnumerator>) -> lapiz_rs::Result<()> {
/// coroutine.as_coroutine().await?;
/// # Ok(())
/// # }
/// ```
///
/// Other types do not compile: see [`Yieldable`]. For an object whose static type
/// says too little, such as `Il2CppObject`, use [`Gc::cast`] first. A C# `Task`
/// is not for coroutines: use [`TaskExt`](crate::task::TaskExt).
///
/// Await these in a future that runs as a C# coroutine: see
/// [`StartCoroutine`](super::StartCoroutine). Anywhere else they fail, because
/// Unity only waits on behalf of a coroutine. A
/// [`UnityExecutor`](crate::task::UnityExecutor) task can await
/// [`run_coroutine`](super::StartCoroutine::run_coroutine).
///
/// The compiler infers `Via`, as for [`Yieldable`].
pub trait CoroutineExt<Via> {
    /// Waits for this as C#'s `yield return` does.
    #[allow(clippy::wrong_self_convention)] // Takes pointers, which are cheap to move.
    fn as_coroutine(self) -> CSharpCoroutine;
}

/// A C# type that converts, at compile time, to `YieldInstruction` or
/// `IEnumerator`, which are what Unity's coroutines wait for.
///
/// Implemented for those two, for classes that implement `IEnumerator`, and for
/// classes derived from any of these. `Via` is how the type converts, which the
/// compiler infers. It exists because Rust would otherwise reject these
/// implementations as overlapping.
///
/// If a class and its parent both declare `IEnumerator`, the compiler cannot
/// choose. Convert such an object first, with
/// [`type_cast::<IEnumerator>()`](Gc::type_cast).
#[diagnostic::on_unimplemented(
    message = "a Unity coroutine cannot wait for a `{Self}`",
    label = "not a `YieldInstruction` or `IEnumerator`",
    note = "for a C# `Task`, use `TaskExt::as_task`"
)]
pub trait Yieldable<Via>: RefType {}

/// [`Yieldable`] because it is `YieldInstruction` or `IEnumerator` itself.
#[derive(Debug)]
pub enum Itself {}

/// [`Yieldable`] because it implements `IEnumerator`.
#[derive(Debug)]
pub enum Enumerator {}

/// [`Yieldable`] because its parent class is, by way of `Via`.
#[derive(Debug)]
pub struct Parent<Via>(PhantomData<Via>);

impl Yieldable<Itself> for YieldInstruction {}
impl Yieldable<Itself> for IEnumerator {}
impl<T> Yieldable<Enumerator> for T where T: RefType + AsMut<IEnumerator> + AsMut<Il2CppObject> {}
/// The generated classes dereference to their parent.
impl<T, Via> Yieldable<Parent<Via>> for T
where
    T: RefType + Deref + AsMut<Il2CppObject>,
    T::Target: Yieldable<Via>,
{
}

impl<T, Via> CoroutineExt<Via> for NonNullGc<T>
where
    T: Yieldable<Via>,
{
    fn as_coroutine(self) -> CSharpCoroutine {
        CSharpCoroutine::new(self)
    }
}

/// For the nullable objects that `bs_cordl` returns. Awaiting null is an error.
impl<T, Via> CoroutineExt<Via> for Gc<T>
where
    T: Yieldable<Via>,
{
    fn as_coroutine(self) -> CSharpCoroutine {
        match NonNullGc::new(self) {
            Some(object) => object.as_coroutine(),
            None => Error::new("the C# yield instruction is null").into(),
        }
    }
}

impl<T, Via> CoroutineExt<Via> for SafePtr<T>
where
    T: Yieldable<Via>,
{
    fn as_coroutine(self) -> CSharpCoroutine {
        self.as_weak().as_coroutine()
    }
}

/// What `bs_cordl` methods return.
impl<T, Via> CoroutineExt<Via> for libil2cpp::Result<T>
where
    T: CoroutineExt<Via>,
{
    fn as_coroutine(self) -> CSharpCoroutine {
        self.map_or_else(|e| Error::from(e).into(), T::as_coroutine)
    }
}
