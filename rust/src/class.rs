//! Runtime checks standing in for Lapiz's compile-time C++ type constraints.

use std::ptr::NonNull;

use libil2cpp::{Il2CppClass, Il2CppReflectionType, NonNullGc, Type};

use crate::{Error, Result};

/// `T`'s class as the non-null `Il2CppClass*` the shim takes.
pub(crate) fn ptr_of<T: Type>() -> NonNull<Il2CppClass> {
    NonNull::from(T::class())
}

/// `T`'s `System.Type` as the shim takes it.
pub(crate) fn reflection_of<T: Type>() -> NonNullGc<Il2CppReflectionType> {
    NonNullGc::from(T::type_().reflection_object())
}

/// Checks that `T` is `namespace.name` or derives from it, as Lapiz's C++
/// `requires` clauses do at compile time.
pub(crate) fn require_subclass<T: Type>(namespace: &str, name: &str) -> Result<NonNull<Il2CppClass>> {
    let base = Il2CppClass::find(namespace, name)
        .ok_or_else(|| Error::new(format!("class {namespace}.{name} not found")))?;
    if base.is_assignable_from(T::class()) {
        Ok(ptr_of::<T>())
    } else {
        Err(Error::new(format!(
            "{}.{} is not a {namespace}.{name}",
            T::NAMESPACE,
            T::CLASS_NAME
        )))
    }
}

/// The `Zenject.IInstaller` check behind Lapiz's `concepts::IInstaller`.
pub(crate) fn installer<T: Type>() -> Result<NonNull<Il2CppClass>> {
    require_subclass::<T>("Zenject", "IInstaller")
}
