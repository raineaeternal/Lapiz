use std::ptr::{self, NonNull};

use libil2cpp::{Il2CppArray, Il2CppObject, RefType, Type};

use crate::{
    Location, Result, callback, class,
    error::{check, check_ptr},
    lapiz_raw as raw,
    zenject::{DiContainer, SceneDecoratorContext},
};

/// A mod's handle for installing Zenject bindings: `Lapiz::Zenject::Zenjector`.
///
/// Lapiz keeps one zenjector per mod for the life of the process, so this is a
/// plain copyable pointer. It is neither `Send` nor `Sync`: use it from the
/// Unity main thread, as Lapiz does.
///
/// Type parameters are libil2cpp [`Type`]s, the Rust counterpart of the C++
/// template parameters in Lapiz's API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Zenjector(NonNull<raw::LapizZenjector>);

fn params(parameters: Option<&mut Il2CppArray<Il2CppObject>>) -> *mut raw::Il2CppArray {
    parameters.map_or(ptr::null_mut(), ptr::from_mut)
}

impl Zenjector {
    /// Returns the zenjector for the mod `mod_id`, creating it on first use.
    ///
    /// Pass the same id and version your mod reports to scotland2 in `setup`.
    pub fn get(mod_id: &str, version: &str, version_long: u64) -> Result<Self> {
        let ptr = unsafe {
            raw::lapiz_zenjector_get(mod_id.as_ptr().cast(), mod_id.len(), version.as_ptr().cast(), version.len(), version_long)
        };
        check_ptr(ptr).map(Self)
    }

    /// The underlying `Lapiz::Zenject::Zenjector*`.
    pub fn as_ptr(self) -> *mut raw::LapizZenjector {
        self.0.as_ptr()
    }

    /// Calls `install` with the container of each installer at `location`,
    /// every time one of them installs its bindings.
    pub fn install<F>(self, location: Location, install: F) -> Result<()>
    where
        F: Fn(&mut DiContainer) + Send + Sync + 'static,
    {
        check(unsafe { raw::lapiz_zenjector_install(self.as_ptr(), location.bits(), callback::install(install)) })
    }

    /// Calls `install` with the container whenever the installer `TBase`
    /// installs its bindings: Lapiz's `Install<TBaseInstaller>(callback)`.
    ///
    /// Fails if `TBase` is not a `Zenject.IInstaller`.
    ///
    /// # Panics
    /// If `TBase`'s class cannot be found.
    pub fn install_with<TBase, F>(self, install: F) -> Result<()>
    where
        TBase: Type,
        F: Fn(&mut DiContainer) + Send + Sync + 'static,
    {
        let base = class::installer::<TBase>()?;
        check(unsafe { raw::lapiz_zenjector_install_with(self.as_ptr(), base, callback::install(install)) })
    }

    /// Installs your installer `T` at `location`: Lapiz's
    /// `Install<T>(location, parameters)`.
    ///
    /// `parameters`, if given, replaces Zenject's constructor injection for the
    /// installer, which then cannot be a `MonoInstaller`.
    ///
    /// Fails if `T` is not a `Zenject.IInstaller`.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn install_installer<T: Type>(
        self,
        location: Location,
        parameters: Option<&mut Il2CppArray<Il2CppObject>>,
    ) -> Result<()> {
        let installer = class::installer::<T>()?;
        check(unsafe {
            raw::lapiz_zenjector_install_installer(self.as_ptr(), installer, location.bits(), params(parameters))
        })
    }

    /// Installs your installer `T` alongside the installer `TBase`: Lapiz's
    /// `Install<T, TBase>(parameters)`. See [`install_installer`](Self::install_installer)
    /// for `parameters`.
    ///
    /// Fails if `T` or `TBase` is not a `Zenject.IInstaller`.
    ///
    /// # Panics
    /// If either class cannot be found.
    pub fn install_installer_with<T: Type, TBase: Type>(
        self,
        parameters: Option<&mut Il2CppArray<Il2CppObject>>,
    ) -> Result<()> {
        let installer = class::installer::<T>()?;
        let base = class::installer::<TBase>()?;
        check(unsafe {
            raw::lapiz_zenjector_install_installer_with(self.as_ptr(), installer, base, params(parameters))
        })
    }

    /// Finds the first `T` in the `SceneDecoratorContext` whose contract name
    /// is `contract`, and passes it to `mutate`: Lapiz's `Mutate<T>`.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn mutate<T, F>(self, contract: &str, mutate: F) -> Result<()>
    where
        T: RefType,
        F: Fn(&mut SceneDecoratorContext, &mut T) + Send + Sync + 'static,
    {
        check(unsafe {
            raw::lapiz_zenjector_mutate(
                self.as_ptr(),
                class::ptr_of::<T>(),
                contract.as_ptr().cast(),
                contract.len(),
                callback::mutate::<T, F>(mutate),
            )
        })
    }

    /// Finds the first `T` in the `SceneDecoratorContext` whose contract name
    /// is `contract`, and binds it into the active container: Lapiz's
    /// `Expose<T>`.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn expose<T: Type>(self, contract: &str) -> Result<()> {
        check(unsafe {
            raw::lapiz_zenjector_expose(self.as_ptr(), class::ptr_of::<T>(), contract.as_ptr().cast(), contract.len())
        })
    }
}

/// Registers every pending Lapiz attribute registration:
/// `Lapiz::Attributes::AutoRegister`.
///
/// This symbol comes straight from liblapiz.so; the shim is not involved.
pub fn auto_register() {
    unsafe { raw::AutoRegister() }
}
