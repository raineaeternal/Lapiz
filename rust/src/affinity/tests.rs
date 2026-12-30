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
