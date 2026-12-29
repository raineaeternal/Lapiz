//! Raw bindgen output for Lapiz's C API, `shared/capi/lapiz_c.h`, plus the crate's safe wrappers.
//!
//! Everything public here is `unsafe` and mirrors the C header one to one.
//! Prefer the typed API at the crate root, which calls the C functions only
//! through the private `safe` module.
#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(missing_docs)]
// The shim never looks inside the Rust types it holds pointers to.
#![allow(improper_ctypes)]

mod bindings {
    include!(concat!(env!("OUT_DIR"), "/qpm", "/bindings.rs"));
}

pub use bindings::*;

/// The C functions without `unsafe`: each wrapper makes one call, converts its
/// pointers and strings, and reads Lapiz's error. Anything more belongs in
/// the module that uses it.
///
/// Managed objects are [`NonNullGc`], or [`Gc`] where null has a meaning.
/// Native handles and classes are [`NonNull`]. The caller must only pass live
/// ones, which is why this module is private to the crate.
pub(crate) mod safe {
    use std::{
        ffi::CStr,
        os::raw::c_char,
        ptr::{self, NonNull},
    };

    use super::{
        AutoRegister, Il2CppArray, Il2CppClass, Il2CppObject, Il2CppReflectionType,
        LapizAffinityHook, LapizDiContainer,
        LapizFromBinder, LapizGameObjectCreationParameters, LapizHookHandle,
        LapizInjectedSlot, LapizInstallCallback, LapizInstantiatedCallback, LapizLocation,
        LapizMutateCallback,
        LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder,
        LapizObjectStateContainer, LapizRedecorateCallback, LapizRedecoratorRegistration,
        LapizSaberModelController, LapizSaberModelFactory, LapizSaberModelRegistrationWrapper,
        LapizScopeConcreteIdArgConditionCopyNonLazyBinder, LapizStr,
        LapizTransform, LapizZenjector,
        lapiz_affinity_hook_install, lapiz_from_new_component_as_view_controller,
        lapiz_from_new_component_on_new_game_object,
        lapiz_hook_handle_is_installed, lapiz_hook_handle_uninstall, lapiz_injected_slot_get,
        lapiz_injected_slot_new, lapiz_last_error, lapiz_object_state_container_free,
        lapiz_object_state_container_new, lapiz_object_state_container_revert,
        lapiz_redecorator_registration_bind, lapiz_redecorator_registration_new,
        lapiz_saber_model_registration_bind, lapiz_saber_model_registration_from_factory,
        lapiz_saber_model_registration_from_prefab, lapiz_saber_model_registration_from_type,
        lapiz_zenjector_expose, lapiz_zenjector_get,
        lapiz_zenjector_install, lapiz_zenjector_install_installer,
        lapiz_zenjector_install_installer_with, lapiz_zenjector_install_with,
        lapiz_zenjector_mutate,
    };
    #[cfg(feature = "async")]
    use super::{
        LapizEnumerator, LapizFrameMoment, LapizIEnumerator, LapizMainThreadExecutor,
        LapizRunnable, LapizTask, LapizTaskContinuation, LapizTaskQueue, lapiz_enumerator_new,
        lapiz_executor_class, lapiz_executor_install, lapiz_executor_queue,
        lapiz_executor_resolve, lapiz_frame_wait, lapiz_task_on_completed, lapiz_task_queue_free,
        lapiz_task_queue_push,
    };
    use libil2cpp::{Gc, NonNullGc};

    use crate::{Error, ModInfo, Result};

    /// A Rust string as the `{data, len}` pair the shim takes.
    pub fn str_slice(value: &str) -> LapizStr {
        LapizStr { data: value.as_ptr().cast(), len: value.len() }
    }

    /// Casts an object to a class that the shim knows and Rust does not. The
    /// caller must have checked that it is one.
    pub fn handle_mut<T, U>(value: &mut T) -> NonNullGc<U> {
        NonNull::from(value).cast().into()
    }

    fn str_ptr(value: &str) -> (*const c_char, usize) {
        (value.as_ptr().cast(), value.len())
    }

    #[cfg(feature = "async")]
    fn has_error() -> bool {
        // SAFETY: returns NULL or a thread-local C string owned by the shim.
        !unsafe { lapiz_last_error() }.is_null()
    }

    /// Copies Lapiz's error for the last call on this thread.
    pub(crate) fn last_error_message() -> String {
        // SAFETY: returns NULL or a NUL-terminated string that stays valid
        // until the next lapiz_* call on this thread. We copy it immediately.
        let ptr = unsafe { lapiz_last_error() };
        if ptr.is_null() {
            "unknown Lapiz error".to_owned()
        } else {
            unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
        }
    }

    fn check(ok: bool) -> Result<()> {
        if ok { Ok(()) } else { Err(Error::last()) }
    }

    /// `P` is `NonNull<T>` or `NonNullGc<T>`.
    fn check_ptr<T, P: From<NonNull<T>>>(ptr: *mut T) -> Result<P> {
        NonNull::new(ptr).map(P::from).ok_or_else(Error::last)
    }

    fn raw_ptr<T>(object: NonNullGc<T>) -> *mut T {
        NonNull::from(object).as_ptr()
    }

    /// Registers every pending Lapiz attribute registration.
    pub fn auto_register() {
        // SAFETY: the shim's implementation takes no arguments and cannot fail.
        unsafe { AutoRegister() }
    }

    /// Returns the zenjector for a mod, creating it on first use.
    pub fn zenjector_get(
        mod_info: &ModInfo,
    ) -> Result<NonNull<LapizZenjector>> {
        let (mod_id, mod_id_len) = str_ptr(&mod_info.id);
        let (version, version_len) = str_ptr(&mod_info.version);
        let version_long = mod_info.version_long as u64;
        // SAFETY: the strings are borrowed for the call, which copies them.
        check_ptr(unsafe {
            lapiz_zenjector_get(mod_id, mod_id_len, version, version_len, version_long)
        })
    }

    /// Runs `callback` with the container of every installer at `location`.
    pub fn zenjector_install(
        zenjector: NonNull<LapizZenjector>,
        location: LapizLocation,
        callback: LapizInstallCallback,
    ) -> Result<()> {
        // SAFETY: `zenjector` is non-null and `callback` is owned by the shim.
        check(unsafe { lapiz_zenjector_install(zenjector.as_ptr(), location, callback) })
    }

    /// Runs `callback` whenever `base_installer` installs its bindings.
    pub fn zenjector_install_with(
        zenjector: NonNull<LapizZenjector>,
        base_installer: NonNull<Il2CppClass>,
        callback: LapizInstallCallback,
    ) -> Result<()> {
        // SAFETY: both pointers are non-null and `callback` is owned by the shim.
        check(unsafe {
            lapiz_zenjector_install_with(zenjector.as_ptr(), base_installer.as_ptr(), callback)
        })
    }

    /// Installs `installer` at `location`.
    pub fn zenjector_install_installer(
        zenjector: NonNull<LapizZenjector>,
        installer: NonNull<Il2CppClass>,
        location: LapizLocation,
        parameters: Option<NonNullGc<Il2CppArray>>,
    ) -> Result<()> {
        let parameters = parameters.map_or(ptr::null_mut(), raw_ptr);
        // SAFETY: the handles are non-null; `parameters` may be null by contract.
        check(unsafe {
            lapiz_zenjector_install_installer(
                zenjector.as_ptr(),
                installer.as_ptr(),
                location,
                parameters,
            )
        })
    }

    /// Installs `installer` alongside `base_installer`.
    pub fn zenjector_install_installer_with(
        zenjector: NonNull<LapizZenjector>,
        installer: NonNull<Il2CppClass>,
        base_installer: NonNull<Il2CppClass>,
        parameters: Option<NonNullGc<Il2CppArray>>,
    ) -> Result<()> {
        let parameters = parameters.map_or(ptr::null_mut(), raw_ptr);
        // SAFETY: the handles are non-null; `parameters` may be null by contract.
        check(unsafe {
            lapiz_zenjector_install_installer_with(
                zenjector.as_ptr(),
                installer.as_ptr(),
                base_installer.as_ptr(),
                parameters,
            )
        })
    }

    /// Passes the instance named by `contract` to `callback`.
    pub fn zenjector_mutate(
        zenjector: NonNull<LapizZenjector>,
        ty: NonNull<Il2CppClass>,
        contract: &str,
        callback: LapizMutateCallback,
    ) -> Result<()> {
        let (contract, contract_len) = str_ptr(contract);
        // SAFETY: the handles are non-null, the string is borrowed for the
        // call, and `callback` is owned by the shim.
        check(unsafe {
            lapiz_zenjector_mutate(
                zenjector.as_ptr(),
                ty.as_ptr(),
                contract,
                contract_len,
                callback,
            )
        })
    }

    /// Binds the instance named by `contract` into the active container.
    pub fn zenjector_expose(
        zenjector: NonNull<LapizZenjector>,
        ty: NonNull<Il2CppClass>,
        contract: &str,
    ) -> Result<()> {
        let (contract, contract_len) = str_ptr(contract);
        // SAFETY: the handles are non-null and the string is borrowed for the call.
        check(unsafe {
            lapiz_zenjector_expose(zenjector.as_ptr(), ty.as_ptr(), contract, contract_len)
        })
    }

    /// Binds a view controller created on a new GameObject. The binder keeps
    /// the returned binding chain alive.
    pub fn from_new_component_as_view_controller(
        binder: &mut LapizFromBinder,
        callback: LapizInstantiatedCallback,
    ) -> Result<&mut LapizScopeConcreteIdArgConditionCopyNonLazyBinder> {
        // SAFETY: the shim returns a live binding owned by `binder`.
        check_ptr(unsafe {
            lapiz_from_new_component_as_view_controller(ptr::from_mut(binder), callback)
        })
        .map(|result: NonNull<_>| unsafe { &mut *result.as_ptr() })
    }

    /// Binds a component created on a new GameObject. The binder keeps the
    /// returned binding chain alive.
    pub fn from_new_component_on_new_game_object<'a>(
        binder: &'a mut LapizFromBinder,
        game_object_info: Option<&mut LapizGameObjectCreationParameters>,
    ) -> Result<&'a mut LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder> {
        let info = game_object_info.map_or(ptr::null_mut(), ptr::from_mut);
        // SAFETY: the shim returns a live binding owned by `binder`; `info`
        // may be null by contract.
        check_ptr(unsafe { lapiz_from_new_component_on_new_game_object(ptr::from_mut(binder), info) })
            .map(|result: NonNull<_>| unsafe { &mut *result.as_ptr() })
    }

    /// Snapshots a transform and its descendants. The caller must free the
    /// result with [`object_state_container_free`].
    pub fn object_state_container_new(
        main_parent: NonNullGc<LapizTransform>,
    ) -> Result<NonNull<LapizObjectStateContainer>> {
        // SAFETY: `main_parent` is non-null.
        check_ptr(unsafe { lapiz_object_state_container_new(raw_ptr(main_parent)) })
    }

    /// Restores the snapshotted objects.
    pub fn object_state_container_revert(
        container: NonNull<LapizObjectStateContainer>,
    ) -> Result<()> {
        // SAFETY: `container` is non-null and still owned by the caller.
        check(unsafe { lapiz_object_state_container_revert(container.as_ptr()) })
    }

    /// Frees a snapshot made by [`object_state_container_new`].
    pub fn object_state_container_free(container: NonNull<LapizObjectStateContainer>) {
        // SAFETY: `container` is non-null and ownership is passed to the shim.
        unsafe { lapiz_object_state_container_free(container.as_ptr()) }
    }

    /// Creates a redecorator registration. Bind it with
    /// [`redecorator_registration_bind`].
    #[allow(clippy::too_many_arguments)]
    pub fn redecorator_registration_new(
        contract: &str,
        prefab_type: NonNullGc<Il2CppReflectionType>,
        container_type: NonNullGc<Il2CppReflectionType>,
        priority: i32,
        chain: bool,
        callback: LapizRedecorateCallback,
    ) -> Result<NonNullGc<LapizRedecoratorRegistration>> {
        let (contract, contract_len) = str_ptr(contract);
        // SAFETY: the type handles are non-null, the string is borrowed for the
        // call, and `callback` is owned by the shim.
        check_ptr(unsafe {
            lapiz_redecorator_registration_new(
                contract,
                contract_len,
                raw_ptr(prefab_type),
                raw_ptr(container_type),
                priority,
                chain,
                callback,
            )
        })
    }

    /// Binds a redecorator registration into a container.
    pub fn redecorator_registration_bind(
        registration: NonNullGc<LapizRedecoratorRegistration>,
        container: NonNullGc<LapizDiContainer>,
    ) -> Result<()> {
        // SAFETY: both handles are non-null.
        check(unsafe {
            lapiz_redecorator_registration_bind(raw_ptr(registration), raw_ptr(container))
        })
    }

    /// Creates a saber registration from one or two model classes. `right`
    /// being `None` uses `left` for both hands.
    pub fn saber_model_registration_from_type(
        left: NonNull<Il2CppClass>,
        right: Option<NonNull<Il2CppClass>>,
        priority: i32,
    ) -> Result<NonNullGc<LapizSaberModelRegistrationWrapper>> {
        let right = right.map_or(ptr::null(), |class| class.as_ptr().cast_const());
        // SAFETY: `left` is non-null; `right` may be null by contract.
        check_ptr(unsafe {
            lapiz_saber_model_registration_from_type(left.as_ptr(), right, priority)
        })
    }

    /// Creates a saber registration from one or two prefabs. `right` being
    /// `None` uses `left` for both hands.
    pub fn saber_model_registration_from_prefab(
        left: NonNullGc<LapizSaberModelController>,
        right: Option<NonNullGc<LapizSaberModelController>>,
        priority: i32,
    ) -> Result<NonNullGc<LapizSaberModelRegistrationWrapper>> {
        let right = right.map_or(ptr::null_mut(), raw_ptr);
        // SAFETY: `left` is non-null; `right` may be null by contract.
        check_ptr(unsafe {
            lapiz_saber_model_registration_from_prefab(raw_ptr(left), right, priority)
        })
    }

    /// Creates a saber registration from one or two factories. A `right` with no
    /// `invoke` uses `left` for both hands.
    pub fn saber_model_registration_from_factory(
        left: LapizSaberModelFactory,
        right: LapizSaberModelFactory,
        priority: i32,
    ) -> Result<NonNullGc<LapizSaberModelRegistrationWrapper>> {
        // SAFETY: both callbacks are owned by the shim.
        check_ptr(unsafe {
            lapiz_saber_model_registration_from_factory(left, right, priority)
        })
    }

    /// Binds a saber registration into a container.
    pub fn saber_model_registration_bind(
        registration: NonNullGc<LapizSaberModelRegistrationWrapper>,
        container: NonNullGc<LapizDiContainer>,
    ) -> Result<()> {
        // SAFETY: both handles are non-null.
        check(unsafe {
            lapiz_saber_model_registration_bind(raw_ptr(registration), raw_ptr(container))
        })
    }

    /// Installs an affinity hook and returns its handle.
    pub fn affinity_hook_install(
        hook: &LapizAffinityHook,
        container: NonNullGc<LapizDiContainer>,
    ) -> Result<NonNullGc<LapizHookHandle>> {
        // SAFETY: the descriptor and container are borrowed for the call, which
        // copies everything it needs.
        check_ptr(unsafe { lapiz_affinity_hook_install(hook, raw_ptr(container)) })
    }

    /// Whether an affinity hook is currently installed.
    pub fn hook_handle_is_installed(handle: NonNullGc<LapizHookHandle>) -> bool {
        // SAFETY: `handle` is non-null and still alive.
        unsafe { lapiz_hook_handle_is_installed(raw_ptr(handle)) }
    }

    /// Uninstalls an affinity hook before its container is disposed.
    pub fn hook_handle_uninstall(handle: NonNullGc<LapizHookHandle>) -> bool {
        // SAFETY: `handle` is non-null and still alive.
        unsafe { lapiz_hook_handle_uninstall(raw_ptr(handle)) }
    }

    /// Allocates an empty injection slot. Create these in statics.
    pub fn injected_slot_new() -> NonNull<LapizInjectedSlot> {
        // SAFETY: the shim allocates a slot or aborts; it does not return null.
        NonNull::new(unsafe { lapiz_injected_slot_new() })
            .expect("lapiz_injected_slot_new returned null")
    }

    /// The slot's object, or null while its hook is not installed.
    pub fn injected_slot_get(
        slot: NonNull<LapizInjectedSlot>,
    ) -> Gc<Il2CppObject> {
        // SAFETY: `slot` is non-null and remains alive for the process.
        Gc::new(unsafe { lapiz_injected_slot_get(slot.as_ptr()) })
    }

    /// The executor in `container` or its closest parent. Binds one if there is none.
    #[cfg(feature = "async")]
    pub fn executor_install(
        container: NonNullGc<LapizDiContainer>,
    ) -> Result<NonNullGc<LapizMainThreadExecutor>> {
        // SAFETY: `container` is non-null.
        check_ptr(unsafe { lapiz_executor_install(raw_ptr(container)) })
    }

    /// The executor in `container` or its closest parent, if any.
    #[cfg(feature = "async")]
    pub fn executor_resolve(
        container: NonNullGc<LapizDiContainer>,
    ) -> Result<Option<NonNullGc<LapizMainThreadExecutor>>> {
        // SAFETY: `container` is non-null.
        let ptr = unsafe { lapiz_executor_resolve(raw_ptr(container)) };
        match NonNullGc::new(ptr) {
            Some(executor) => Ok(Some(executor)),
            // Lapiz clears its error at the start of the call, so a null
            // result with no error means "not installed", not a failure.
            None if !has_error() => Ok(None),
            None => Err(Error::last()),
        }
    }

    /// The class of MainThreadExecutor.
    #[cfg(feature = "async")]
    pub fn executor_class() -> Result<&'static Il2CppClass> {
        // SAFETY: returns null or a process-wide class that is never freed.
        unsafe { lapiz_executor_class().as_ref() }.ok_or_else(Error::last)
    }

    /// A new handle to the executor's queue. Free it with [`task_queue_free`].
    #[cfg(feature = "async")]
    pub fn executor_queue(
        executor: NonNullGc<LapizMainThreadExecutor>,
    ) -> Result<NonNull<LapizTaskQueue>> {
        // SAFETY: `executor` is non-null and still alive.
        check_ptr(unsafe { lapiz_executor_queue(raw_ptr(executor)) })
    }

    /// Queues `runnable` for the next frame, on any thread.
    #[cfg(feature = "async")]
    pub fn task_queue_push(queue: NonNull<LapizTaskQueue>, runnable: LapizRunnable) {
        // SAFETY: `queue` is live, and Lapiz owns `runnable`.
        unsafe { lapiz_task_queue_push(queue.as_ptr(), runnable) }
    }

    /// Frees a handle from [`executor_queue`].
    #[cfg(feature = "async")]
    pub fn task_queue_free(queue: NonNull<LapizTaskQueue>) {
        // SAFETY: the caller gives up its live handle.
        unsafe { lapiz_task_queue_free(queue.as_ptr()) }
    }

    /// Runs `runnable` the next time that Unity reaches `moment`.
    #[cfg(feature = "async")]
    pub fn frame_wait(moment: LapizFrameMoment, runnable: LapizRunnable) -> Result<()> {
        // SAFETY: Lapiz owns `runnable`, and checks `moment`.
        check(unsafe { lapiz_frame_wait(moment, runnable) })
    }

    /// Invokes `continuation` when `task` completes.
    #[cfg(feature = "async")]
    pub fn task_on_completed(
        task: NonNullGc<LapizTask>,
        continuation: LapizTaskContinuation,
    ) -> Result<()> {
        // SAFETY: `task` is non-null and the shim owns `continuation`.
        check(unsafe { lapiz_task_on_completed(raw_ptr(task), continuation) })
    }

    /// A new C# coroutine that runs `enumerator`.
    #[cfg(feature = "async")]
    pub fn enumerator_new(enumerator: LapizEnumerator) -> Result<NonNullGc<LapizIEnumerator>> {
        // SAFETY: the shim owns `enumerator`.
        check_ptr(unsafe { lapiz_enumerator_new(enumerator) })
    }
}

/// Lapiz's task queue and frame steps for tests on a PC, which has no
/// `liblapiz.so`. They behave like `src/utilities/TaskQueue.cpp`.
#[cfg(all(test, feature = "async"))]
pub(crate) mod fake {
    use std::{cell::RefCell, mem, ptr::NonNull, sync::Mutex};

    use super::{LapizFrameMoment, LapizRunnable, LapizTaskQueue};

    struct Work(LapizRunnable);

    // SAFETY: the C API lets any thread push, run or drop it.
    unsafe impl Send for Work {}

    impl Work {
        fn run(self) {
            let raw = mem::ManuallyDrop::new(self);
            // SAFETY: runs or drops only once, as the C API says.
            unsafe { raw.0.run.unwrap()(raw.0.user_data) }
        }
    }

    impl Drop for Work {
        fn drop(&mut self) {
            // SAFETY: as in `run`.
            unsafe { self.0.drop.unwrap()(self.0.user_data) }
        }
    }

    type Queue = Mutex<Option<Vec<Work>>>;

    // Already const; the lint misfires on Android's thread_local expansion.
    thread_local! {
        #[allow(clippy::missing_const_for_thread_local)]
        static WOKEN: RefCell<Option<Vec<Work>>> = const { RefCell::new(None) };
        /// Per test, as each runs on its own thread.
        #[allow(clippy::missing_const_for_thread_local)]
        static WAITING: RefCell<Vec<(LapizFrameMoment, Work)>> = const { RefCell::new(Vec::new()) };
    }

    pub fn queue_new() -> NonNull<LapizTaskQueue> {
        let queue: Box<Queue> = Box::new(Mutex::new(Some(Vec::new())));
        NonNull::from(Box::leak(queue)).cast()
    }

    fn queue<'a>(queue: NonNull<LapizTaskQueue>) -> &'a Queue {
        // SAFETY: comes from `queue_new`, and tests keep it alive.
        unsafe { queue.cast().as_ref() }
    }

    pub fn queue_run(handle: NonNull<LapizTaskQueue>) {
        let ready = queue(handle).lock().unwrap().as_mut().map(mem::take);
        ready.into_iter().flatten().for_each(Work::run);
    }

    pub fn queue_close(handle: NonNull<LapizTaskQueue>) {
        let ready = queue(handle).lock().unwrap().take();
        drop(ready);
    }

    /// Unity reaches `moment`.
    pub fn frame_run(moment: LapizFrameMoment) {
        let (now, later) = WAITING.take().into_iter().partition(|(m, _)| *m == moment);
        WAITING.set(later);
        let now: Vec<_> = now;
        WOKEN.set(Some(Vec::new()));
        now.into_iter().for_each(|(_, work)| work.run());
        WOKEN.take().into_iter().flatten().for_each(Work::run);
    }

    #[unsafe(no_mangle)]
    extern "C" fn lapiz_task_queue_push(handle: *const LapizTaskQueue, runnable: LapizRunnable) {
        let work = Work(runnable);
        let mut ready = queue(NonNull::new(handle.cast_mut()).unwrap()).lock().unwrap();
        let rejected = match &mut *ready {
            Some(ready) => {
                WOKEN.with_borrow_mut(|woken| woken.as_mut().unwrap_or(ready).push(work));
                None
            }
            None => Some(work),
        };
        // Dropping work can push more, which locks the queue again.
        drop(ready);
        drop(rejected);
    }

    #[unsafe(no_mangle)]
    extern "C" fn lapiz_task_queue_free(handle: *mut LapizTaskQueue) {
        // SAFETY: comes from `queue_new`, and is freed once.
        drop(unsafe { Box::from_raw(handle.cast::<Queue>()) });
    }

    #[unsafe(no_mangle)]
    extern "C" fn lapiz_last_error() -> *const std::ffi::c_char {
        std::ptr::null()
    }

    #[unsafe(no_mangle)]
    extern "C" fn lapiz_frame_wait(moment: LapizFrameMoment, runnable: LapizRunnable) -> bool {
        WAITING.with_borrow_mut(|waiting| waiting.push((moment, Work(runnable))));
        true
    }
}
