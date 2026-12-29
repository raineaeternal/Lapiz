//! Installing bindings with a zenjector.
//!
//! Shows the three ways to run code when Zenject builds a scene:
//!
//! * [`Zenjector::install`] at a [`Location`], Lapiz's named install points;
//! * [`Zenjector::install_with`] next to a specific game installer;
//! * [`Zenjector::expose`] and [`Zenjector::mutate`] on objects that live in a
//!   `SceneDecoratorContext`, such as the gameplay HUD.
//!
//! Game classes come from `bs_cordl`. Each needs its feature in `Cargo.toml`.
mod common;

use lapiz_rs::{
    Location,
    bs_cordl::GlobalNamespace::{CoreGameHUDController, StandardGameplayInstaller},
    zenject::DiContainer,
};
use log::{error, info};

common::example_mod!("lapiz-example-zenjector", "0.1.0");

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
        // Add bindings here, with the container's Bind methods.
    })?;

    // Runs whenever this exact installer runs, the one for standard (solo and
    // party) levels, rather than at a Location.
    // It is a compile error if the type is not a Zenject installer.
    zenjector.install_with::<StandardGameplayInstaller, _>(|container| {
        info!("standard level is installing into {}", describe(container));
    })?;

    // Rebinds the HUD, with the combo, score and energy bar, from the environment scene into the gameplay
    // container, so gameplay objects can inject a CoreGameHUDController.
    zenjector.expose::<CoreGameHUDController>(ENVIRONMENT)?;

    // Changes the HUD as soon as the environment scene creates it, before
    // anything else sees it.
    zenjector.mutate::<CoreGameHUDController, _>(ENVIRONMENT, |_context, hud| {
        match hud.get_name() {
            Ok(name) => info!("mutating HUD object {}", *name),
            Err(e) => error!("could not read the HUD's name: {}", lapiz_rs::Error::from(e)),
        }
    })?;

    Ok(())
}

/// Names a container for the log, using a C# property.
fn describe(container: &mut DiContainer) -> String {
    let validating = container.get_IsValidating().unwrap_or(false);
    format!("container {:p} (validating: {validating})", container)
}
