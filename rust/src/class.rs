//! Compile-time checks of C# inheritance, like the type constraints of Lapiz's C++
//! templates.
//!
//! They follow `Deref` from a class to its base, which `bs_cordl`'s classes have. A
//! class that you declare yourself needs it too, to be used as an [`Installer`] or
//! [`SaberModel`]:
//!
//! ```
//! use std::ops::{Deref, DerefMut};
//!
//! use lapiz_rs::{Location, ModInfo, Zenjector, bs_cordl::Zenject::MonoInstaller};
//! use lapiz_rs::libil2cpp::unsafe_impl_reference_type;
//!
//! #[repr(C)]
//! struct MyInstaller {
//!     base: MonoInstaller,
//! }
//! unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for MyInstaller.base => MyMod.MyInstaller);
//!
//! impl Deref for MyInstaller {
//!     type Target = MonoInstaller;
//!     fn deref(&self) -> &MonoInstaller {
//!         &self.base
//!     }
//! }
//!
//! fn install(zenjector: Zenjector) -> lapiz_rs::Result<()> {
//!     zenjector.install_installer::<MyInstaller, _>(Location::MENU, None)
//! }
//! ```
//!
//! The last type parameters of these functions say how a class meets the check. The
//! compiler finds them, so write `_`.

use std::{marker::PhantomData, ops::Deref, ptr::NonNull};

use bs_cordl::{GlobalNamespace::SaberModelController, Zenject::IInstaller};
use libil2cpp::{Il2CppClass, Il2CppReflectionType, NonNullGc, Type};

/// A check holds because of the class itself.
#[derive(Debug)]
pub enum Itself {}

/// A check holds because it does for the parent class, by way of `Via`.
#[derive(Debug)]
pub struct Parent<Via>(PhantomData<Via>);

/// A class that implements `Zenject.IInstaller`: Lapiz's `concepts::IInstaller`.
///
/// ```compile_fail,E0277
/// # use lapiz_rs::{Zenjector, bs_cordl::GlobalNamespace::PauseController};
/// # fn install(zenjector: Zenjector) -> lapiz_rs::Result<()> {
/// // A PauseController is not an installer.
/// zenjector.install_with::<PauseController, _>(|_| {})
/// # }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a `Zenject.IInstaller`",
    note = "if it is a class of your own, implement `Deref` to its base class"
)]
pub trait Installer<Via> {}
impl<T: AsRef<IInstaller>> Installer<Itself> for T {}
impl<T: Deref<Target: Installer<Via>>, Via> Installer<Parent<Via>> for T {}

/// `SaberModelController`, or a class that derives from it.
///
/// ```compile_fail,E0277
/// # use lapiz_rs::{SaberModelRegistration, bs_cordl::GlobalNamespace::PauseController, zenject::DiContainer};
/// # fn install(container: &mut DiContainer) {
/// // A PauseController is not a saber model.
/// let _ = SaberModelRegistration::from_type::<PauseController, _>(container, 0);
/// # }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a `SaberModelController`",
    note = "if it is a class of your own, implement `Deref` to its base class"
)]
pub trait SaberModel<Via> {}
impl SaberModel<Itself> for SaberModelController {}
impl<T: Deref<Target: SaberModel<Via>>, Via> SaberModel<Parent<Via>> for T {}

/// `T`'s class as the non-null `Il2CppClass*` the shim takes.
pub(crate) fn ptr_of<T: Type>() -> NonNull<Il2CppClass> {
    NonNull::from(T::class())
}

/// `T`'s `System.Type` as the shim takes it.
pub(crate) fn reflection_of<T: Type>() -> NonNullGc<Il2CppReflectionType> {
    NonNullGc::from(T::type_().reflection_object())
}
