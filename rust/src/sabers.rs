//! `Lapiz::Sabers`: custom saber models.

use std::ptr::NonNull;

use bs_cordl::GlobalNamespace::SaberModelController;
use libil2cpp::{Gc, Il2CppObject, NonNullGc, RefType, Type};

use crate::{
    Result, callback,
    class::{self, SaberModel},
    lapiz_raw as raw,
    zenject::DiContainer,
};

/// The prefab as its base class.
fn prefab<T: RefType + SaberModel<Via>, Via>(prefab: &mut T) -> NonNullGc<SaberModelController> {
    NonNull::from(prefab).cast().into()
}

/// A bound saber model registration: Lapiz's `SaberModelRegistrationWrapper`.
///
/// Lapiz's `SaberModelProvider` uses the bound registration with the highest
/// priority for new saber models. Each constructor creates the registration
/// and binds it into `container` in one step; call it from an install callback
/// at a player [`Location`](crate::Location), such as
/// [`Location::PLAYER`](crate::Location::PLAYER).
///
/// Model types must derive from `SaberModelController`, which
/// [`SaberModel`] checks at compile time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaberModelRegistration(NonNull<raw::LapizSaberModelRegistrationWrapper>);

impl SaberModelRegistration {
    /// Instantiates `T` for both hands.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn from_type<T: Type + SaberModel<Via>, Via>(container: &mut DiContainer, priority: i32) -> Result<Self> {
        let ty = class::ptr_of::<T>();
        Self::bind(container, raw::safe::saber_model_registration_from_type(ty, None, priority))
    }

    /// Instantiates `L` for the left hand and `R` for the right.
    ///
    /// # Panics
    /// If either class cannot be found.
    pub fn from_types<L, R, ViaL, ViaR>(container: &mut DiContainer, priority: i32) -> Result<Self>
    where
        L: Type + SaberModel<ViaL>,
        R: Type + SaberModel<ViaR>,
    {
        let left = class::ptr_of::<L>();
        let right = class::ptr_of::<R>();
        Self::bind(
            container,
            raw::safe::saber_model_registration_from_type(left, Some(right), priority),
        )
    }

    /// Clones `prefab` for both hands.
    pub fn from_prefab<T, Via>(container: &mut DiContainer, prefab: &mut T, priority: i32) -> Result<Self>
    where
        T: RefType + SaberModel<Via>,
    {
        let model = self::prefab(prefab);
        Self::bind(
            container,
            raw::safe::saber_model_registration_from_prefab(model, None, priority),
        )
    }

    /// Clones `left` for the left hand and `right` for the right.
    pub fn from_prefabs<L, R, ViaL, ViaR>(
        container: &mut DiContainer,
        left: &mut L,
        right: &mut R,
        priority: i32,
    ) -> Result<Self>
    where
        L: RefType + SaberModel<ViaL>,
        R: RefType + SaberModel<ViaR>,
    {
        let left = prefab(left);
        let right = prefab(right);
        Self::bind(
            container,
            raw::safe::saber_model_registration_from_prefab(left, Some(right), priority),
        )
    }

    /// Calls `factory` to build the model for both hands.
    pub fn from_factory<T, F, Via>(container: &mut DiContainer, factory: F, priority: i32) -> Result<Self>
    where
        T: RefType + SaberModel<Via>,
        F: Fn() -> Gc<T> + Send + Sync + 'static,
    {
        Self::bind(
            container,
            raw::safe::saber_model_registration_from_factory(
                callback::saber_factory::<T, F>(factory),
                callback::no_saber_factory(),
                priority,
            ),
        )
    }

    /// Calls `left` and `right` to build each hand's model.
    pub fn from_factories<L, R, FL, FR, ViaL, ViaR>(container: &mut DiContainer, left: FL, right: FR, priority: i32) -> Result<Self>
    where
        L: RefType + SaberModel<ViaL>,
        R: RefType + SaberModel<ViaR>,
        FL: Fn() -> Gc<L> + Send + Sync + 'static,
        FR: Fn() -> Gc<R> + Send + Sync + 'static,
    {
        Self::bind(
            container,
            raw::safe::saber_model_registration_from_factory(
                callback::saber_factory::<L, FL>(left),
                callback::saber_factory::<R, FR>(right),
                priority,
            ),
        )
    }

    /// Binds a freshly made wrapper, so the container keeps it alive.
    fn bind(container: &mut DiContainer, wrapper: Result<NonNullGc<raw::LapizSaberModelRegistrationWrapper>>) -> Result<Self> {
        let wrapper = wrapper?;
        raw::safe::saber_model_registration_bind(wrapper, container.into())?;
        Ok(Self(wrapper.into()))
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
