//! `Lapiz::Zenject::ZenjectExtensions`: binder helpers.

use crate::{
    Result, callback,
    lapiz_raw as raw,
    zenject::{
        FromBinder, GameObjectCreationParameters, InjectContext, NameTransformScopeConcreteIdArgConditionCopyNonLazyBinder,
        ScopeConcreteIdArgConditionCopyNonLazyBinder,
    },
};

/// Binds a view controller on a new inactive `GameObject` with a `Canvas`, and
/// swaps in a `VRGraphicRaycaster` once Zenject instantiates it.
///
/// `on_instantiated`, if given, runs after that with the inject context and the
/// new view controller.
pub fn from_new_component_as_view_controller<F>(
    binder: &mut FromBinder,
    on_instantiated: Option<F>,
) -> Result<&mut ScopeConcreteIdArgConditionCopyNonLazyBinder>
where
    F: Fn(&mut InjectContext, &mut libil2cpp::Il2CppObject) + Send + Sync + 'static,
{
    let callback = on_instantiated.map_or_else(callback::no_instantiated, callback::instantiated);
    raw::safe::from_new_component_as_view_controller(binder, callback)
}

/// Binds a component on a new `GameObject`. `None` uses default
/// `GameObjectCreationParameters`.
pub fn from_new_component_on_new_game_object<'a>(
    binder: &'a mut FromBinder,
    game_object_info: Option<&mut GameObjectCreationParameters>,
) -> Result<&'a mut NameTransformScopeConcreteIdArgConditionCopyNonLazyBinder> {
    raw::safe::from_new_component_on_new_game_object(binder, game_object_info)
}
