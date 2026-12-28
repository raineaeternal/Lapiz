//! Installing bindings with a zenjector.
//!
//! Shows the three ways to run code when Zenject builds a scene:
//!
//! * [`Zenjector::install`] at a [`Location`], Lapiz's named install points;
//! * [`Zenjector::install_with`] next to a specific game installer;
//! * [`Zenjector::expose`] and [`Zenjector::mutate`] on objects that live in a
//!   `SceneDecoratorContext`, such as the gameplay HUD.
//!
//! Game classes are declared as libil2cpp reference types: a `#[repr(C)]`
//! struct holding the object header, plus `unsafe_impl_reference_type!`
//! naming the C# class. Most Beat Saber classes are in the global namespace,
//! so the name alone is enough.
#![cfg(target_os = "android")]

mod common;

use lapiz_rs::{
    Location,
    libil2cpp::{Il2CppObject, Il2CppString, RefType, unsafe_impl_reference_type},
    zenject::DiContainer,
};
use tracing::{error, info};

common::example_mod!("lapiz-example-zenjector", "0.1.0");

/// The installer for standard (solo and party) levels. [`Location::PLAYER`]
/// would also cover campaign and multiplayer levels.
#[repr(C)]
struct StandardGameplayInstaller {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for StandardGameplayInstaller.object => StandardGameplayInstaller);

/// The in-level HUD: combo, score and energy bar. It is part of the
/// environment scene, which Zenject loads through a `SceneDecoratorContext`.
#[repr(C)]
struct CoreGameHUDController {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for CoreGameHUDController.object => CoreGameHUDController);

/// The contract name of the environment scene's `SceneDecoratorContext`.
/// Lapiz compares it with the context's `_decoratedContractName`; check that
/// field in the scene you target if a mutation never fires.
const ENVIRONMENT: &str = "Environment";

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    if let Err(e) = install() {
        error!("installing bindings failed: {e}");
    }
}

fn install() -> lapiz_rs::Result<()> {
    let zenjector = zenjector()?;

    // Runs every time one of these scenes installs its bindings. Locations
    // are bit flags, so one callback can cover several.
    zenjector.install(Location::MENU | Location::PLAYER, |container| {
        info!("installing into {}", describe(container));
        // Add bindings here, for example by invoking the container's
        // Bind/BindInstance methods through libil2cpp.
    })?;

    // Runs whenever this exact installer runs, rather than at a Location.
    // Lapiz checks that the type really is a Zenject installer.
    zenjector.install_with::<StandardGameplayInstaller, _>(|container| {
        info!("standard level is installing into {}", describe(container));
    })?;

    // Rebinds the HUD from the environment scene into the gameplay
    // container, so gameplay objects can inject a CoreGameHUDController.
    zenjector.expose::<CoreGameHUDController>(ENVIRONMENT)?;

    // Changes the HUD as soon as the environment scene creates it, before
    // anything else sees it.
    zenjector.mutate::<CoreGameHUDController, _>(ENVIRONMENT, |_context, hud| {
        let name: &Il2CppString = match hud.as_object_mut().invoke("get_name", ()) {
            Ok(name) => name,
            Err(e) => return error!("could not read the HUD's name: {e:?}"),
        };
        info!("mutating HUD object {name}");
    })?;

    Ok(())
}

/// Names a container for the log, using a C# property through libil2cpp.
fn describe(container: &mut DiContainer) -> String {
    let validating: bool = container.as_object_mut().invoke("get_IsValidating", ()).unwrap_or(false);
    format!("container {:p} (validating: {validating})", container)
}
