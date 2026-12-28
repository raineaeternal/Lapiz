//! `Lapiz::Objects`: prefab redecoration and object state snapshots.

use std::ptr::{self, NonNull};

use libil2cpp::{Gc, Il2CppObject, RefType, Type};

use crate::{
    Result, callback, class,
    error::{check, check_ptr},
    lapiz_raw as raw,
    zenject::DiContainer,
};

/// A snapshot of a transform's children: `Lapiz::Objects::ObjectStateContainer`.
///
/// Records each descendant's active state, local pose, scale and parent, so
/// [`revert`](Self::revert) can restore them. Freed on drop.
#[derive(Debug)]
pub struct ObjectStateContainer(NonNull<raw::LapizObjectStateContainer>);

impl ObjectStateContainer {
    /// Snapshots every descendant of `main_parent`, a `UnityEngine.Transform`.
    ///
    /// Fails if `T` is not a `Transform` or the Unity object was destroyed.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn new<T: RefType>(main_parent: &mut T) -> Result<Self> {
        class::require_subclass::<T>("UnityEngine", "Transform")?;
        let transform = ptr::from_mut(main_parent).cast();
        check_ptr(unsafe { raw::lapiz_object_state_container_new(transform) }).map(Self)
    }

    /// Restores every snapshotted object that still exists.
    pub fn revert(&mut self) -> Result<()> {
        check(unsafe { raw::lapiz_object_state_container_revert(self.0.as_ptr()) })
    }
}

impl Drop for ObjectStateContainer {
    fn drop(&mut self) {
        unsafe { raw::lapiz_object_state_container_free(self.0.as_ptr()) }
    }
}

/// A bound prefab redecorator: `Lapiz::Objects::TemplateRedecoratorRegistration`.
///
/// Before Zenject instantiates the prefab stored in field `contract` of
/// `TContainer`, Lapiz passes it to your callback and uses what it returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RedecoratorRegistration(NonNull<raw::LapizRedecoratorRegistration>);

impl RedecoratorRegistration {
    /// Creates a redecorator and binds it into `container`'s first ancestor,
    /// as Lapiz's `Registration<TPrefab, TContainer>` and
    /// `RegisterRedecorator` do. Call it from an install callback.
    ///
    /// * `contract`: the prefab's field name on `TContainer`, for example
    ///   `_normalBasicNotePrefab` on `BeatmapObjectsInstaller`.
    /// * `priority`: higher runs first.
    /// * `chain`: whether lower-priority redecorators still run afterwards.
    ///
    /// # Panics
    /// If either class cannot be found.
    pub fn register<TPrefab, TContainer, F>(
        container: &mut DiContainer,
        contract: &str,
        priority: i32,
        chain: bool,
        redecorate: F,
    ) -> Result<Self>
    where
        TPrefab: RefType,
        TContainer: Type,
        F: Fn(Gc<TPrefab>) -> Gc<TPrefab> + Send + Sync + 'static,
    {
        let prefab_type = ptr::from_ref(TPrefab::type_().reflection_object()).cast_mut();
        let container_type = ptr::from_ref(TContainer::type_().reflection_object()).cast_mut();
        let registration = check_ptr(unsafe {
            raw::lapiz_redecorator_registration_new(
                contract.as_ptr().cast(),
                contract.len(),
                prefab_type,
                container_type,
                priority,
                chain,
                callback::redecorate::<TPrefab, F>(redecorate),
            )
        })?;
        // Bind right away: from here the container keeps the object alive.
        check(unsafe { raw::lapiz_redecorator_registration_bind(registration.as_ptr(), container) })?;
        Ok(Self(registration))
    }

    /// The underlying `TemplateRedecoratorRegistration*`.
    pub fn as_ptr(self) -> *mut raw::LapizRedecoratorRegistration {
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
