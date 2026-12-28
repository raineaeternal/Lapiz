//! Runtime checks standing in for Lapiz's compile-time C++ type constraints.

use std::ptr;

use libil2cpp::{Il2CppClass, Type};

use crate::{Error, Result};

/// `T`'s class as the `Il2CppClass*` the shim takes.
pub(crate) fn ptr_of<T: Type>() -> *mut Il2CppClass {
    ptr::from_ref(T::class()).cast_mut()
}

/// Checks that `T` is `namespace.name` or derives from it, as Lapiz's C++
/// `requires` clauses do at compile time.
pub(crate) fn require_subclass<T: Type>(namespace: &str, name: &str) -> Result<*mut Il2CppClass> {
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
pub(crate) fn installer<T: Type>() -> Result<*mut Il2CppClass> {
    require_subclass::<T>("Zenject", "IInstaller")
}
