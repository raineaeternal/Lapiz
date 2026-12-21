//! Turns Rust closures into the `{invoke, user_data, drop}` structs that the C
//! shim expects.
//!
//! [`UserData`] owns the boxed closure. Handing it to the shim with
//! [`UserData::into_raw`] transfers ownership: the shim calls `drop` once the
//! last C++ copy of the callback is destroyed, which rebuilds the `UserData`
//! and frees the box. Lapiz may run the callback from any thread and from
//! inside itself, so closures must be `Fn + Send + Sync`. A panic inside a
//! callback aborts the process, because a panic cannot unwind out of an
//! `extern "C"` function.

use std::{ffi::c_void, marker::PhantomData, mem::ManuallyDrop, ptr::NonNull, sync::Mutex};

use libil2cpp::{Gc, Il2CppObject, RefType};

use crate::{
    lapiz_raw::{
        LapizInstallCallback, LapizInstantiatedCallback, LapizMutateCallback, LapizOnceCallback,
        LapizRedecorateCallback, LapizSaberModelController, LapizSaberModelFactory,
    },
    zenject::{DiContainer, InjectContext, SceneDecoratorContext},
};

/// An owned, boxed closure that can travel through C as a `void*`.
///
/// Dropping a `UserData` frees the closure. [`into_raw`](Self::into_raw) gives
/// the box to C instead, and [`drop_raw`] (the `drop` function the shim calls)
/// takes it back and frees it.
pub(crate) struct UserData<F> {
    ptr: NonNull<F>,
    _owns: PhantomData<Box<F>>,
}

impl<F> UserData<F> {
    pub(crate) fn new(f: F) -> Self {
        Self { ptr: NonNull::from(Box::leak(Box::new(f))), _owns: PhantomData }
    }

    /// Releases ownership to C. Pair the pointer with [`drop_raw::<F>`].
    pub(crate) fn into_raw(self) -> *mut c_void {
        ManuallyDrop::new(self).ptr.as_ptr().cast()
    }

    /// Takes back ownership of a pointer from [`into_raw`](Self::into_raw).
    ///
    /// # Safety
    /// `raw` must come from `UserData::<F>::into_raw` and not be reclaimed yet.
    pub(crate) unsafe fn from_raw(raw: *mut c_void) -> Self {
        Self { ptr: unsafe { NonNull::new_unchecked(raw.cast()) }, _owns: PhantomData }
    }

    /// Borrows the closure behind a pointer from [`into_raw`](Self::into_raw).
    ///
    /// # Safety
    /// As for [`from_raw`](Self::from_raw), and the closure must outlive `'a`.
    pub(crate) unsafe fn borrow<'a>(raw: *mut c_void) -> &'a F {
        unsafe { &*raw.cast::<F>() }
    }
}

impl<F> Drop for UserData<F> {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from Box::leak and is owned by this UserData.
        drop(unsafe { Box::from_raw(self.ptr.as_ptr()) });
    }
}

/// The `drop` function given to the shim for a `UserData<F>`.
pub(crate) unsafe extern "C" fn drop_raw<F>(user_data: *mut c_void) {
    // SAFETY: the shim passes back the pointer from into_raw, once.
    drop(unsafe { UserData::<F>::from_raw(user_data) });
}

/// Builds one of the shim's callback structs around `f`.
macro_rules! c_callback {
    ($ty:ident, $f:expr, $invoke:expr) => {{
        $ty { invoke: Some($invoke), user_data: UserData::new($f).into_raw(), drop: Some(drop_raw::<F>) }
    }};
}

pub(crate) fn install<F>(f: F) -> LapizInstallCallback
where
    F: Fn(&mut DiContainer) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<F: Fn(&mut DiContainer)>(ud: *mut c_void, container: *mut DiContainer) {
        let f = unsafe { UserData::<F>::borrow(ud) };
        if let Some(container) = unsafe { container.as_mut() } {
            f(container)
        }
    }
    c_callback!(LapizInstallCallback, f, invoke::<F>)
}

pub(crate) fn mutate<T, F>(f: F) -> LapizMutateCallback
where
    T: RefType,
    F: Fn(&mut SceneDecoratorContext, &mut T) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<T: RefType, F: Fn(&mut SceneDecoratorContext, &mut T)>(
        ud: *mut c_void,
        context: *mut SceneDecoratorContext,
        instance: *mut Il2CppObject,
    ) {
        let f = unsafe { UserData::<F>::borrow(ud) };
        // Lapiz found `instance` by searching for T's class, so it is a T.
        if let (Some(context), Some(instance)) = unsafe { (context.as_mut(), instance.cast::<T>().as_mut()) } {
            f(context, instance)
        }
    }
    c_callback!(LapizMutateCallback, f, invoke::<T, F>)
}

pub(crate) fn instantiated<F>(f: F) -> LapizInstantiatedCallback
where
    F: Fn(&mut InjectContext, &mut Il2CppObject) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<F: Fn(&mut InjectContext, &mut Il2CppObject)>(
        ud: *mut c_void,
        context: *mut InjectContext,
        instance: *mut Il2CppObject,
    ) {
        let f = unsafe { UserData::<F>::borrow(ud) };
        if let (Some(context), Some(instance)) = unsafe { (context.as_mut(), instance.as_mut()) } {
            f(context, instance)
        }
    }
    c_callback!(LapizInstantiatedCallback, f, invoke::<F>)
}

pub(crate) fn no_instantiated() -> LapizInstantiatedCallback {
    LapizInstantiatedCallback { invoke: None, user_data: std::ptr::null_mut(), drop: None }
}

pub(crate) fn saber_factory<T, F>(f: F) -> LapizSaberModelFactory
where
    T: RefType,
    F: Fn() -> Gc<T> + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<T: RefType, F: Fn() -> Gc<T>>(ud: *mut c_void) -> *mut LapizSaberModelController {
        let f = unsafe { UserData::<F>::borrow(ud) };
        let mut model = f();
        model.get_pointer_mut().cast()
    }
    c_callback!(LapizSaberModelFactory, f, invoke::<T, F>)
}

pub(crate) fn no_saber_factory() -> LapizSaberModelFactory {
    LapizSaberModelFactory { invoke: None, user_data: std::ptr::null_mut(), drop: None }
}

pub(crate) fn redecorate<T, F>(f: F) -> LapizRedecorateCallback
where
    T: RefType,
    F: Fn(Gc<T>) -> Gc<T> + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<T: RefType, F: Fn(Gc<T>) -> Gc<T>>(
        ud: *mut c_void,
        prefab: *mut Il2CppObject,
    ) -> *mut Il2CppObject {
        let f = unsafe { UserData::<F>::borrow(ud) };
        // Lapiz only calls this with prefabs of the registered prefab type T.
        let mut result = f(Gc::new(prefab.cast::<T>()));
        result.get_pointer_mut().cast()
    }
    c_callback!(LapizRedecorateCallback, f, invoke::<T, F>)
}

/// A closure that the shim calls at most once. It is freed when called, or by
/// the shim's `drop` if it never is.
pub(crate) fn once<F>(f: F) -> LapizOnceCallback
where
    F: FnOnce() + Send + 'static,
{
    type Slot<F> = Mutex<Option<F>>;

    unsafe extern "C" fn invoke<F: FnOnce()>(ud: *mut c_void) {
        let slot = unsafe { UserData::<Slot<F>>::borrow(ud) };
        // Unlock before calling, in case `f` drops the callback.
        let f = slot.lock().unwrap().take();
        if let Some(f) = f {
            f()
        }
    }
    LapizOnceCallback {
        invoke: Some(invoke::<F>),
        user_data: UserData::<Slot<F>>::new(Mutex::new(Some(f))).into_raw(),
        drop: Some(drop_raw::<Slot<F>>),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::{UserData, drop_raw};

    struct CountDrops(Arc<AtomicUsize>);

    impl Drop for CountDrops {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn dropping_user_data_frees_the_closure() {
        let drops = Arc::new(AtomicUsize::new(0));
        drop(UserData::new(CountDrops(drops.clone())));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn into_raw_hands_ownership_to_drop_raw() {
        let drops = Arc::new(AtomicUsize::new(0));
        let raw = UserData::new(CountDrops(drops.clone())).into_raw();
        assert_eq!(drops.load(Ordering::SeqCst), 0, "into_raw must not free");
        assert!(Arc::ptr_eq(&unsafe { UserData::<CountDrops>::borrow(raw) }.0, &drops));
        unsafe { drop_raw::<CountDrops>(raw) };
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}
