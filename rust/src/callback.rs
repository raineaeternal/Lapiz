//! Turns Rust closures into the `{invoke, user_data, drop}` structs that the C
//! shim expects.
//!
//! `user_data` points to a box holding one of the closure types below, such as
//! [`InstallFn`], so its type is known on both sides. The shim owns it, and
//! calls `drop` once the last C++ copy of the callback is destroyed. Lapiz may
//! run the callback from any thread and from inside itself, so closures must be
//! `Fn + Send + Sync`. A panic inside a callback aborts the process, because a
//! panic cannot unwind out of an `extern "C"` function.

use std::ptr;

use libil2cpp::{Gc, Il2CppObject, RefType};

use crate::{
    lapiz_raw::{
        LapizInstallCallback, LapizInstantiatedCallback, LapizMutateCallback, LapizRedecorateCallback,
        LapizSaberModelController, LapizSaberModelFactory,
    },
    zenject::{DiContainer, InjectContext, SceneDecoratorContext},
};

pub struct InstallFn(Box<dyn Fn(&mut DiContainer) + Send + Sync>);
#[allow(clippy::type_complexity)]
pub struct MutateFn(Box<dyn Fn(&mut SceneDecoratorContext, *mut Il2CppObject) + Send + Sync>);
#[allow(clippy::type_complexity)]
pub struct InstantiatedFn(Box<dyn Fn(&mut InjectContext, &mut Il2CppObject) + Send + Sync>);
pub struct SaberFactoryFn(Box<dyn Fn() -> *mut LapizSaberModelController + Send + Sync>);
pub struct RedecorateFn(Box<dyn Fn(*mut Il2CppObject) -> *mut Il2CppObject + Send + Sync>);

pub(crate) fn install<F>(f: F) -> LapizInstallCallback
where
    F: Fn(&mut DiContainer) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke(f: *mut InstallFn, container: *mut DiContainer) {
        // SAFETY: the shim passes the live pointer from `into_raw`.
        let f = unsafe { &*f };
        if let Some(container) = unsafe { container.as_mut() } {
            (f.0)(container)
        }
    }
    LapizInstallCallback {
        invoke: Some(invoke),
        user_data: into_raw(InstallFn(Box::new(f))),
        drop: Some(drop_raw::<InstallFn>),
    }
}

pub(crate) fn mutate<T, F>(f: F) -> LapizMutateCallback
where
    T: RefType,
    F: Fn(&mut SceneDecoratorContext, &mut T) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke(
        f: *mut MutateFn,
        context: *mut SceneDecoratorContext,
        instance: *mut Il2CppObject,
    ) {
        // SAFETY: as in `install`.
        let f = unsafe { &*f };
        if let Some(context) = unsafe { context.as_mut() } {
            (f.0)(context, instance)
        }
    }
    let f = move |context: &mut SceneDecoratorContext, instance: *mut Il2CppObject| {
        // SAFETY: Lapiz found `instance` by searching for T's class, so it is a T.
        if let Some(instance) = unsafe { instance.cast::<T>().as_mut() } {
            f(context, instance)
        }
    };
    LapizMutateCallback {
        invoke: Some(invoke),
        user_data: into_raw(MutateFn(Box::new(f))),
        drop: Some(drop_raw::<MutateFn>),
    }
}

pub(crate) fn instantiated<F>(f: F) -> LapizInstantiatedCallback
where
    F: Fn(&mut InjectContext, &mut Il2CppObject) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke(
        f: *mut InstantiatedFn,
        context: *mut InjectContext,
        instance: *mut Il2CppObject,
    ) {
        // SAFETY: as in `install`.
        let f = unsafe { &*f };
        if let (Some(context), Some(instance)) = unsafe { (context.as_mut(), instance.as_mut()) } {
            (f.0)(context, instance)
        }
    }
    LapizInstantiatedCallback {
        invoke: Some(invoke),
        user_data: into_raw(InstantiatedFn(Box::new(f))),
        drop: Some(drop_raw::<InstantiatedFn>),
    }
}

pub(crate) fn no_instantiated() -> LapizInstantiatedCallback {
    LapizInstantiatedCallback { invoke: None, user_data: ptr::null_mut(), drop: None }
}

pub(crate) fn saber_factory<T, F>(f: F) -> LapizSaberModelFactory
where
    T: RefType,
    F: Fn() -> Gc<T> + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke(f: *mut SaberFactoryFn) -> *mut LapizSaberModelController {
        // SAFETY: as in `install`.
        let f = unsafe { &*f };
        (f.0)()
    }
    // The caller has checked that T is a SaberModelController.
    let f = move || f().get_pointer_mut().cast();
    LapizSaberModelFactory {
        invoke: Some(invoke),
        user_data: into_raw(SaberFactoryFn(Box::new(f))),
        drop: Some(drop_raw::<SaberFactoryFn>),
    }
}

pub(crate) fn no_saber_factory() -> LapizSaberModelFactory {
    LapizSaberModelFactory { invoke: None, user_data: ptr::null_mut(), drop: None }
}

pub(crate) fn redecorate<T, F>(f: F) -> LapizRedecorateCallback
where
    T: RefType,
    F: Fn(Gc<T>) -> Gc<T> + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke(f: *mut RedecorateFn, prefab: *mut Il2CppObject) -> *mut Il2CppObject {
        // SAFETY: as in `install`.
        let f = unsafe { &*f };
        (f.0)(prefab)
    }
    // Lapiz only calls this with prefabs of the registered prefab type T.
    let f = move |prefab: *mut Il2CppObject| f(Gc::new(prefab.cast::<T>())).get_pointer_mut().cast();
    LapizRedecorateCallback {
        invoke: Some(invoke),
        user_data: into_raw(RedecorateFn(Box::new(f))),
        drop: Some(drop_raw::<RedecorateFn>),
    }
}

/// Gives `value` to C, which frees it with [`drop_raw`].
fn into_raw<T>(value: T) -> *mut T {
    Box::into_raw(Box::new(value))
}

/// The `drop` function for a pointer from [`into_raw`].
unsafe extern "C" fn drop_raw<T>(value: *mut T) {
    // SAFETY: the shim passes back the pointer from `into_raw`, once.
    drop(unsafe { Box::from_raw(value) });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::install;

    #[test]
    fn the_shim_owns_the_closure_until_it_drops_it() {
        let captured = Arc::new(());
        let callback = install({
            let captured = captured.clone();
            move |_| drop(captured.clone())
        });
        assert_eq!(Arc::strong_count(&captured), 2, "creating the callback must not free the closure");
        unsafe { callback.drop.unwrap()(callback.user_data) };
        assert_eq!(Arc::strong_count(&captured), 1);
    }
}
