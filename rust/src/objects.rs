//! `Lapiz::Objects`: prefab redecoration and object state snapshots.

use std::ptr::NonNull;

use bs_cordl::UnityEngine::Transform;
use libil2cpp::{Gc, Il2CppObject, RefType, Type};

use crate::{
    Result, callback, class,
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
    /// Snapshots every descendant of `main_parent`. Fails if the Unity object was
    /// destroyed.
    pub fn new(main_parent: &mut Transform) -> Result<Self> {
        raw::safe::object_state_container_new(main_parent.into()).map(Self)
    }

    /// Restores every snapshotted object that still exists.
    pub fn revert(&mut self) -> Result<()> {
        raw::safe::object_state_container_revert(self.0)
    }
}

impl Drop for ObjectStateContainer {
    fn drop(&mut self) {
        raw::safe::object_state_container_free(self.0)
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
        let prefab_type = class::reflection_of::<TPrefab>();
        let container_type = class::reflection_of::<TContainer>();
        let registration = raw::safe::redecorator_registration_new(
            contract,
            prefab_type,
            container_type,
            priority,
            chain,
            callback::redecorate::<TPrefab, F>(redecorate),
        )?;
        // Bind right away: from here the container keeps the object alive.
        raw::safe::redecorator_registration_bind(registration, container.into())?;
        Ok(Self(registration.into()))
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
