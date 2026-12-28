//! Zenject types that Lapiz passes to and from your code.
//!
//! Each is a libil2cpp reference type (`Type` + `RefType`), so you can call
//! its C# methods through libil2cpp, for example
//! `container.invoke("BindInterfacesAndSelfTo", ...)`. Only the object header
//! is declared; reach fields and methods through il2cpp.

use libil2cpp::{Il2CppObject, unsafe_impl_reference_type};

macro_rules! zenject_type {
    ($($(#[$meta:meta])* $name:ident;)*) => {$(
        $(#[$meta])*
        #[repr(C)]
        #[derive(Debug)]
        pub struct $name {
            object: Il2CppObject,
        }

        unsafe_impl_reference_type!(in ::libil2cpp for $name.object => Zenject.$name);
    )*};
}

zenject_type! {
    /// `Zenject.DiContainer`: where install callbacks add bindings.
    DiContainer;
    /// `Zenject.SceneDecoratorContext`: the context a mutation found its object in.
    SceneDecoratorContext;
    /// `Zenject.InjectContext`.
    InjectContext;
    /// `Zenject.FromBinder`: the binder returned by `Bind<T>()`.
    FromBinder;
    /// `Zenject.ScopeConcreteIdArgConditionCopyNonLazyBinder`.
    ScopeConcreteIdArgConditionCopyNonLazyBinder;
    /// `Zenject.NameTransformScopeConcreteIdArgConditionCopyNonLazyBinder`.
    NameTransformScopeConcreteIdArgConditionCopyNonLazyBinder;
    /// `Zenject.GameObjectCreationParameters`.
    GameObjectCreationParameters;
}
