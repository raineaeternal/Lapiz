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

/// Used by `#[affinity_hook]`. Not public API.
#[doc(hidden)]
pub mod __private {
    use std::{
        cell::Cell,
        ffi::c_void,
        process,
        sync::{
            OnceLock,
            atomic::{AtomicPtr, Ordering},
        },
        thread,
    };

    use libil2cpp::{Il2CppClass, MethodInfo, Parameters, Return, ThisParameter, WrapRaw};

    // The compile-time check of `#[hook(Class::Method)]`.
    pub use quest_hook::signature;

    use super::InjectedSlot;
    use crate::{Error, Result};

    /// The state behind one hook static.
    #[derive(Debug)]
    pub struct HookState {
        /// Next function in the chain; null while not installed.
        trampoline: AtomicPtr<c_void>,
        /// Only allocated for `#[inject]` hooks.
        injected: OnceLock<InjectedSlot>,
    }

    impl HookState {
        #[allow(clippy::new_without_default)]
        pub const fn new() -> Self {
            Self {
                trampoline: AtomicPtr::new(std::ptr::null_mut()),
                injected: OnceLock::new(),
            }
        }

        pub fn trampoline(&'static self) -> &'static AtomicPtr<c_void> {
            &self.trampoline
        }

        pub fn injected_slot(&'static self) -> &'static InjectedSlot {
            self.injected.get_or_init(InjectedSlot::new)
        }

        /// The trampoline. Panics with `not_installed` if null.
        pub fn original(&self, not_installed: &str) -> *mut c_void {
            let ptr = self.trampoline.load(Ordering::Acquire);
            assert!(!ptr.is_null(), "{not_installed}");
            ptr
        }
    }

    /// Finds a hookable method matching `T`, `P` and `R`.
    pub fn resolve<T: ThisParameter, P: Parameters, R: Return>(
        class: Option<&'static Il2CppClass>,
        namespace: &str,
        class_name: &str,
        method: &str,
    ) -> Result<&'static MethodInfo> {
        let full_name = if namespace.is_empty() {
            format!("{class_name}.{method}")
        } else {
            format!("{namespace}.{class_name}.{method}")
        };
        let class = class
            .or_else(|| Il2CppClass::find(namespace, class_name))
            .ok_or_else(|| Error::new(format!("{full_name}: class not found")))?;
        let found = class
            .find_method_callee::<T, P, R>(method)
            .map_err(|e| Error::new(format!("{full_name}: no method with the hook's signature ({e:?})")))?;
        if found.is_abstract() || found.raw().methodPointer.is_none() {
            return Err(Error::new(format!("{full_name}: method has no code to hook")));
        }
        Ok(found)
    }

    thread_local! {
        // Already const; the lint misfires on Android's thread_local expansion.
        #[allow(clippy::missing_const_for_thread_local)]
        static CURRENT_METHOD: Cell<*const MethodInfo> = const { Cell::new(std::ptr::null()) };
    }

    /// Holds the current hook's `MethodInfo` until dropped.
    pub struct MethodScope {
        previous: *const MethodInfo,
    }

    impl Drop for MethodScope {
        fn drop(&mut self) {
            CURRENT_METHOD.with(|current| current.set(self.previous));
        }
    }

    pub fn enter(method: *const MethodInfo) -> MethodScope {
        MethodScope {
            previous: CURRENT_METHOD.with(|current| current.replace(method)),
        }
    }

    /// Aborts if a Rust panic is about to leave a hook, as il2cpp cannot handle
    /// one. C# exceptions do not count as panics, so they pass. `catch_unwind`
    /// would abort on those too.
    pub struct AbortOnPanic {
        already_panicking: bool,
    }

    impl AbortOnPanic {
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            Self { already_panicking: thread::panicking() }
        }
    }

    impl Drop for AbortOnPanic {
        fn drop(&mut self) {
            if !self.already_panicking && thread::panicking() {
                process::abort();
            }
        }
    }

    /// The innermost running hook's `MethodInfo` on this thread, or null.
    pub fn current_method() -> *const MethodInfo {
        CURRENT_METHOD.with(Cell::get)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use libil2cpp::{Il2CppObject, MethodInfo};

    // `inject` is only resolved when written first.
    use crate::{affinity_hook, inject};

    #[affinity_hook("", "Calculator", "AddThenDouble")]
    fn add_then_double(x: i32) -> i32 {
        add_then_double.original(x + 1)
    }

    #[affinity_hook("", "Sink", "Consume", final)]
    fn unit_return(_x: u8) {}

    #[affinity_hook("", "Echo", "Echo", mod_id = "test-mod", before = "a", after = "b", after = "c")]
    #[inject(Il2CppObject)]
    /// Doc comments after #[inject] are kept.
    fn injected_hook(x: i32) -> i32 {
        x
    }

    #[inject(Il2CppObject)]
    #[affinity_hook("", "Echo", "Echo")]
    fn inject_written_first(x: i32) -> i32 {
        x
    }

    #[affinity_hook("", "Probe", "Probe")]
    fn forwards_method(x: i32) -> i32 {
        forwards_method.original(x)
    }

    #[affinity_hook("", "Object", "Get")]
    fn instance_method(this: &mut Il2CppObject, value: bool) -> bool {
        let _ = this;
        value
    }

    /// Methods with signatures like those of `bs_cordl`.
    #[allow(non_snake_case, unused_variables)]
    mod game {
        use libil2cpp::{ByRefMut, Gc, Il2CppObject, Il2CppString, NonNullGc, Result, Void};

        use crate::affinity_hook;

        trait Bindings {
            fn Find_String0(&mut self, name: Gc<Il2CppString>, index: i32, found: ByRefMut<i32>) -> Result<Gc<Il2CppObject>>;
            fn Current(&mut self) -> Result<i32>;
            fn Count(name: Gc<Il2CppString>) -> Result<Void>;
        }
        impl Bindings for Il2CppObject {
            fn Find_String0(&mut self, name: Gc<Il2CppString>, index: i32, found: ByRefMut<i32>) -> Result<Gc<Il2CppObject>> {
                unimplemented!()
            }
            fn Current(&mut self) -> Result<i32> {
                unimplemented!()
            }
            fn Count(name: Gc<Il2CppString>) -> Result<Void> {
                unimplemented!()
            }
        }

        #[affinity_hook(Il2CppObject::Find_String0, method = "Find")]
        fn same_types(this: &mut Il2CppObject, name: Gc<Il2CppString>, index: i32, found: ByRefMut<i32>) -> Gc<Il2CppObject> {
            same_types.original(this, name, index, found)
        }

        // Every way to write a reference is the same C# type.
        #[affinity_hook(Il2CppObject::Find_String0, method = "Find")]
        fn other_references(
            #[this] object: Option<&mut Il2CppObject>,
            name: &mut Il2CppString,
            index: i32,
            found: ByRefMut<i32>,
        ) -> NonNullGc<Il2CppObject> {
            other_references.original(object, name, index, found)
        }

        #[affinity_hook(Il2CppObject::Find_String0, method = "Find")]
        fn untyped(
            this: &mut Il2CppObject,
            #[untyped] name: Gc<Il2CppObject>,
            index: i32,
            found: ByRefMut<i32>,
        ) -> Gc<Il2CppObject> {
            untyped.original(this, name, index, found)
        }

        #[affinity_hook(Il2CppObject::Current, untyped_return)]
        fn untyped_return(this: &mut Il2CppObject) -> ByRefMut<i32> {
            untyped_return.original(this)
        }

        #[affinity_hook(Il2CppObject::Count)]
        fn static_method(name: Gc<Il2CppString>) {
            static_method.original(name)
        }

        #[affinity_hook(Il2CppObject::NotInRust, unchecked)]
        fn unchecked(this: &mut Il2CppObject, value: f32) {
            unchecked.original(this, value)
        }
    }

    extern "C-unwind" fn double(x: i32, _method: *const MethodInfo) -> i32 {
        x * 2
    }

    /// Returns the `MethodInfo` pointer's low bits.
    extern "C-unwind" fn method_low_bits(_x: i32, method: *const MethodInfo) -> i32 {
        method as usize as i32
    }

    #[test]
    fn hook_calls_original_through_trampoline() {
        // What flamingo does on install.
        add_then_double.state.trampoline().store(double as *mut _, Ordering::Release);
        assert_eq!(__affinity_hook_add_then_double(4, std::ptr::null()), 10);
        assert_eq!(add_then_double.original(4), 8);
    }

    #[test]
    fn original_forwards_the_hooks_method_info() {
        forwards_method.state.trampoline().store(method_low_bits as *mut _, Ordering::Release);
        let method = 0x1234 as *const MethodInfo;
        assert_eq!(__affinity_hook_forwards_method(0, method), 0x1234);
        // Null outside a hook.
        assert_eq!(forwards_method.original(0), 0);
    }

    #[test]
    fn method_scopes_nest() {
        let outer = 0x10 as *const MethodInfo;
        let inner = 0x20 as *const MethodInfo;
        let _outer = super::__private::enter(outer);
        {
            let _inner = super::__private::enter(inner);
            assert_eq!(super::__private::current_method(), inner);
        }
        assert_eq!(super::__private::current_method(), outer);
    }

    #[test]
    #[should_panic(expected = "affinity hook `unit_return` called original() while not installed")]
    fn original_panics_when_not_installed() {
        unit_return.original(1);
    }

    #[affinity_hook("", "Panics", "Panics")]
    fn panics() {
        panic!("boom");
    }

    #[test]
    fn a_panic_leaving_a_hook_aborts() {
        const CHILD: &str = "LAPIZ_RS_ABORT_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let _ = std::panic::catch_unwind(|| __affinity_hook_panics(std::ptr::null()));
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "affinity::tests::a_panic_leaving_a_hook_aborts", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("boom"));
    }

    #[test]
    fn hooks_keep_their_bodies() {
        assert_eq!(__affinity_hook_injected_hook(3, std::ptr::null()), 3);
        assert_eq!(__affinity_hook_inject_written_first(5, std::ptr::null()), 5);
        let mut object = std::mem::MaybeUninit::<Il2CppObject>::zeroed();
        let this = Some(unsafe { object.assume_init_mut() });
        assert!(__affinity_hook_instance_method(this, true, std::ptr::null()));
    }

    /// Never called (needs the Android shim); pins the generated API.
    #[allow(dead_code)]
    fn generated_api() {
        // With `extern "C"`, a C# exception from the original would abort.
        let _: extern "C-unwind" fn(i32, *const MethodInfo) -> i32 = __affinity_hook_add_then_double;
        let _: fn(&'static InjectedHookHook) -> libil2cpp::Gc<Il2CppObject> = InjectedHookHook::injected;
        let _: fn(&'static InjectedHookHook) -> crate::Result<super::HookBuilder> = InjectedHookHook::builder;
        let _: unsafe fn(&'static AddThenDoubleHook, super::HookTarget) -> super::HookBuilder =
            AddThenDoubleHook::builder_for;
        let _: fn(
            &'static UnitReturnHook,
            &mut crate::zenject::DiContainer,
        ) -> crate::Result<super::HookHandle> = UnitReturnHook::install;
        let _: fn(&InstanceMethodHook, &mut Il2CppObject, bool) -> bool = InstanceMethodHook::original;
    }
}
