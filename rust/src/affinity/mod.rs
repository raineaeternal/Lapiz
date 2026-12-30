//! `Lapiz::Affinity`: hooks whose lifetime follows a Zenject container.
//!
//! A hook installs when its container is ready and uninstalls when it is
//! disposed, so one installed at
//! [`Location::GAME_CORE`](crate::Location::GAME_CORE) only runs during a level.
//!
//! Declare hooks with [`#[affinity_hook]`](crate::affinity_hook) and install
//! them from a [`Zenjector::install`](crate::Zenjector::install) callback:
//!
//! ```no_run
//! use lapiz_rs::bs_cordl::GlobalNamespace::{GameplayCoreSceneSetupData, PauseController};
//! use lapiz_rs::{Location, ModInfo, Zenjector, affinity_hook};
//!
//! #[affinity_hook(PauseController::Pause, after = "other-mod")]
//! #[inject(GameplayCoreSceneSetupData)] // optional
//! fn pause(this: &mut PauseController) {
//!     let _setup = pause.injected();
//!     pause.original(this)
//! }
//!
//! fn late_load() -> lapiz_rs::Result<()> {
//!     let mod_info = ModInfo::new("my-mod".into(), "0.1.0".into(), 0);
//!     Zenjector::get(&mod_info)?.install(Location::GAME_CORE, |container| {
//!         pause.install(container).expect("PauseController.Pause not found");
//!     })
//! }
//! # fn main() { let _ = late_load; }
//! ```
//!
//! Hooks use the C# signature, with `this` first for instance methods.
//! With a path as the target, the types are checked against `bs_cordl`'s when the
//! mod compiles:
//!
//! ```compile_fail,E0277
//! use lapiz_rs::{affinity_hook, bs_cordl::GlobalNamespace::PauseController};
//!
//! #[affinity_hook(PauseController::OnApplicationPause)]
//! fn application_pause(this: &mut PauseController, paused: i32) { // it is a bool
//!     application_pause.original(this, paused)
//! }
//! ```
//!
//! `install` then checks them against the game's method, which is the only check
//! for a target given as strings.
//!
//! C# exceptions pass through hooks, for example from the original method to its
//! caller. A Rust panic that would leave a hook aborts the game.

use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::atomic::AtomicPtr,
};

use libil2cpp::{Gc, Il2CppClass, Il2CppObject, MethodInfo, RefType};

use crate::{ModInfo, Result, class, lapiz_raw as raw, zenject::DiContainer};

#[doc(hidden)]
pub mod __private;
#[cfg(test)]
mod tests;

/// What an affinity hook replaces.
#[derive(Debug, Clone, Copy)]
pub enum HookTarget {
    /// A native function address. It is called with the il2cpp convention:
    /// the hook's parameters plus a trailing `const MethodInfo*`.
    Address(*mut c_void),
    /// An il2cpp method; its `methodPointer` is hooked.
    Method(&'static MethodInfo),
}

// SAFETY: both variants refer to immutable, process-wide code or metadata;
// the enum never dereferences an address itself.
unsafe impl Send for HookTarget {}
unsafe impl Sync for HookTarget {}

/// A GC-safe slot that holds a hook's injected object while the hook is
/// installed. [`#[affinity_hook]`](crate::affinity_hook) makes one per
/// `#[inject(T)]` hook.
#[derive(Debug)]
pub struct InjectedSlot(NonNull<raw::LapizInjectedSlot>);

// SAFETY: the slot is a heap safe_ptr that is never freed. Lapiz writes it on
// the main thread when the hook installs; readers only load the pointer.
unsafe impl Send for InjectedSlot {}
unsafe impl Sync for InjectedSlot {}

impl InjectedSlot {
    /// Allocates an empty slot. It is never freed, so create slots in statics.
    pub fn new() -> Self {
        Self(raw::safe::injected_slot_new())
    }

    /// The injected object, or null while the hook is not installed.
    ///
    /// # Safety
    /// The slot must belong to a hook built with `inject::<T>`.
    pub unsafe fn get<T: RefType>(&self) -> Gc<T> {
        let mut object = raw::safe::injected_slot_get(self.0);
        Gc::new(object.get_pointer_mut().cast::<T>())
    }

    fn as_ptr(&self) -> *mut raw::LapizInjectedSlot {
        self.0.as_ptr()
    }
}

impl Default for InjectedSlot {
    fn default() -> Self {
        Self::new()
    }
}

/// Configures and installs one affinity hook: Lapiz's `AffinityHookBuilder`.
///
/// Usually made by the `builder` method of a
/// [`#[affinity_hook]`](crate::affinity_hook) static.
#[derive(Debug)]
#[must_use = "a hook does nothing until `install` is called"]
pub struct HookBuilder {
    name: &'static str,
    hook: *mut c_void,
    trampoline: &'static AtomicPtr<c_void>,
    target: HookTarget,
    mod_info: ModInfo,
    before: Vec<String>,
    after: Vec<String>,
    is_final: bool,
    injected: Option<(NonNull<Il2CppClass>, &'static InjectedSlot)>,
}

impl HookBuilder {
    /// Starts a hook named `name`, owned by the mod `mod_info`, which
    /// Lapiz records on the hook handle.
    ///
    /// # Safety
    /// `hook` must be an `extern "C-unwind"` function with exactly `target`'s
    /// signature, `target` must be valid, and `trampoline` must belong to this
    /// hook alone.
    pub unsafe fn new(
        name: &'static str,
        hook: *mut c_void,
        trampoline: &'static AtomicPtr<c_void>,
        mod_info: ModInfo,
        target: HookTarget,
    ) -> Self {
        Self {
            name,
            hook,
            trampoline,
            target,
            mod_info,
            before: Vec::new(),
            after: Vec::new(),
            is_final: false,
            injected: None,
        }
    }

    /// Runs this hook before (called earlier than) every hook of `mod_id`.
    pub fn before(mut self, mod_id: &str) -> Self {
        self.before.push(mod_id.to_owned());
        self
    }

    /// Runs this hook after (called later than) every hook of `mod_id`.
    pub fn after(mut self, mod_id: &str) -> Self {
        self.after.push(mod_id.to_owned());
        self
    }

    /// Makes this the final hook, closest to the original function. (`final`
    /// is a reserved word in Rust.)
    pub fn final_hook(mut self) -> Self {
        self.is_final = true;
        self
    }

    /// When the hook installs, resolves a `T` from the container and stores it
    /// in `slot`: Lapiz's `MAKE_AFFINITY_HOOK_INJECTED`. Hooks marked
    /// `#[inject(T)]` call this for you.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn inject<T: RefType>(mut self, slot: &'static InjectedSlot) -> Self {
        self.injected = Some((class::ptr_of::<T>(), slot));
        self
    }

    /// Binds the hook's `HookHandle` into `container`. Zenject installs the
    /// hook once the container's bindings are ready, and uninstalls it when
    /// the container is disposed.
    ///
    /// Fails if the target cannot be resolved. If flamingo later refuses the
    /// hook, Lapiz aborts the game.
    pub fn install(self, container: &mut DiContainer) -> Result<HookHandle> {
        use raw::safe::str_slice as s;

        let before: Vec<raw::LapizStr> = self.before.iter().map(|m| s(m)).collect();
        let after: Vec<raw::LapizStr> = self.after.iter().map(|m| s(m)).collect();
        let (target, method) = match self.target {
            HookTarget::Address(addr) => (addr, ptr::null()),
            HookTarget::Method(method) => (ptr::null_mut(), ptr::from_ref(method)),
        };
        let (injected_class, injected) = self
            .injected
            .map_or((ptr::null_mut(), ptr::null_mut()), |(class, slot)| (class.as_ptr(), slot.as_ptr()));

        let desc = raw::LapizAffinityHook {
            mod_id: s(&self.mod_info.id),
            mod_version: s(&self.mod_info.version),
            mod_version_long: self.mod_info.version_long as u64,
            name: s(self.name),
            target,
            method,
            hook: self.hook,
            trampoline: self.trampoline.as_ptr(),
            before: before.as_ptr(),
            before_len: before.len(),
            after: after.as_ptr(),
            after_len: after.len(),
            is_final: self.is_final,
            injected_class,
            injected,
        };
        raw::safe::affinity_hook_install(&desc, container.into()).map(|handle| HookHandle(handle.into()))
    }
}

/// An installed hook's `Lapiz::Affinity::HookHandle`.
///
/// It is a managed object kept alive by the container it was bound into, and
/// can also be resolved from that container by id `"mod_id:hook_name"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HookHandle(NonNull<raw::LapizHookHandle>);

impl HookHandle {
    /// Wraps a `HookHandle*`, for example one resolved from a container.
    ///
    /// # Safety
    /// `ptr` must be a valid `Lapiz.Affinity.HookHandle*`.
    pub unsafe fn from_ptr(ptr: NonNull<raw::LapizHookHandle>) -> Self {
        Self(ptr)
    }

    /// The underlying `HookHandle*`.
    pub fn as_ptr(self) -> *mut raw::LapizHookHandle {
        self.0.as_ptr()
    }

    /// The handle as an il2cpp object.
    ///
    /// # Safety
    /// The container it was bound into must still be alive.
    pub unsafe fn as_object<'a>(self) -> &'a mut Il2CppObject {
        unsafe { &mut *self.as_ptr().cast() }
    }

    /// Whether the hook is currently installed.
    ///
    /// # Safety
    /// The container it was bound into must still be alive.
    pub unsafe fn is_installed(self) -> bool {
        raw::safe::hook_handle_is_installed(self.0.into())
    }

    /// Uninstalls the hook before its container is disposed. Returns false if
    /// it was not installed or flamingo could not remove it.
    ///
    /// # Safety
    /// The container it was bound into must still be alive.
    pub unsafe fn uninstall(self) -> bool {
        raw::safe::hook_handle_uninstall(self.0.into())
    }
}
