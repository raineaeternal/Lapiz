//! `Lapiz::Sabers`: custom saber models.

use std::ptr::{self, NonNull};

use libil2cpp::{Gc, Il2CppObject, RefType, Type};

use crate::{
    Result, callback, class,
    error::{check, check_ptr},
    lapiz_raw as raw,
    zenject::DiContainer,
};

const NAMESPACE: &str = "";
const SABER_MODEL_CONTROLLER: &str = "SaberModelController";

fn saber_model<T: Type>() -> Result<*mut libil2cpp::Il2CppClass> {
    class::require_subclass::<T>(NAMESPACE, SABER_MODEL_CONTROLLER)
}

fn prefab<T: RefType>(prefab: &mut T) -> Result<*mut raw::LapizSaberModelController> {
    saber_model::<T>()?;
    Ok(ptr::from_mut(prefab).cast())
}

/// A bound saber model registration: Lapiz's `SaberModelRegistrationWrapper`.
///
/// Lapiz's `SaberModelProvider` uses the bound registration with the highest
/// priority for new saber models. Each constructor creates the registration
/// and binds it into `container` in one step; call it from an install callback
/// at a player [`Location`](crate::Location), such as
/// [`Location::PLAYER`](crate::Location::PLAYER).
///
/// Model types must derive from `SaberModelController`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaberModelRegistration(NonNull<raw::LapizSaberModelRegistrationWrapper>);

impl SaberModelRegistration {
    /// Instantiates `T` for both hands.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn from_type<T: Type>(container: &mut DiContainer, priority: i32) -> Result<Self> {
        let ty = saber_model::<T>()?;
        Self::bind(container, unsafe { raw::lapiz_saber_model_registration_from_type(ty, ptr::null(), priority) })
    }

    /// Instantiates `L` for the left hand and `R` for the right.
    ///
    /// # Panics
    /// If either class cannot be found.
    pub fn from_types<L: Type, R: Type>(container: &mut DiContainer, priority: i32) -> Result<Self> {
        let (left, right) = (saber_model::<L>()?, saber_model::<R>()?);
        Self::bind(container, unsafe { raw::lapiz_saber_model_registration_from_type(left, right, priority) })
    }

    /// Clones `prefab` for both hands.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn from_prefab<T: RefType>(container: &mut DiContainer, prefab: &mut T, priority: i32) -> Result<Self> {
        let model = self::prefab(prefab)?;
        Self::bind(container, unsafe {
            raw::lapiz_saber_model_registration_from_prefab(model, ptr::null_mut(), priority)
        })
    }

    /// Clones `left` for the left hand and `right` for the right.
    ///
    /// # Panics
    /// If either class cannot be found.
    pub fn from_prefabs<L: RefType, R: RefType>(
        container: &mut DiContainer,
        left: &mut L,
        right: &mut R,
        priority: i32,
    ) -> Result<Self> {
        let (left, right) = (prefab(left)?, prefab(right)?);
        Self::bind(container, unsafe { raw::lapiz_saber_model_registration_from_prefab(left, right, priority) })
    }

    /// Calls `factory` to build the model for both hands.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn from_factory<T, F>(container: &mut DiContainer, factory: F, priority: i32) -> Result<Self>
    where
        T: RefType,
        F: Fn() -> Gc<T> + Send + Sync + 'static,
    {
        saber_model::<T>()?;
        Self::bind(container, unsafe {
            raw::lapiz_saber_model_registration_from_factory(
                callback::saber_factory::<T, F>(factory),
                callback::no_saber_factory(),
                priority,
            )
        })
    }

    /// Calls `left` and `right` to build each hand's model.
    ///
    /// # Panics
    /// If either class cannot be found.
    pub fn from_factories<L, R, FL, FR>(container: &mut DiContainer, left: FL, right: FR, priority: i32) -> Result<Self>
    where
        L: RefType,
        R: RefType,
        FL: Fn() -> Gc<L> + Send + Sync + 'static,
        FR: Fn() -> Gc<R> + Send + Sync + 'static,
    {
        saber_model::<L>()?;
        saber_model::<R>()?;
        Self::bind(container, unsafe {
            raw::lapiz_saber_model_registration_from_factory(
                callback::saber_factory::<L, FL>(left),
                callback::saber_factory::<R, FR>(right),
                priority,
            )
        })
    }

    /// Binds a freshly made wrapper, so the container keeps it alive.
    fn bind(container: &mut DiContainer, wrapper: *mut raw::LapizSaberModelRegistrationWrapper) -> Result<Self> {
        let wrapper = check_ptr(wrapper)?;
        check(unsafe { raw::lapiz_saber_model_registration_bind(wrapper.as_ptr(), container) })?;
        Ok(Self(wrapper))
    }

    /// The underlying `SaberModelRegistrationWrapper*`.
    pub fn as_ptr(self) -> *mut raw::LapizSaberModelRegistrationWrapper {
        self.0.as_ptr()
    }

    /// The registration as an il2cpp object.
    ///
    /// # Safety
    /// The container it was bound into must still be alive.
    pub unsafe fn as_object<'a>(self) -> &'a mut Il2CppObject {
        unsafe { &mut *self.as_ptr().cast() }
    }
}
