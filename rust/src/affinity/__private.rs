//! Used by `#[affinity_hook]`. Not public API.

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
