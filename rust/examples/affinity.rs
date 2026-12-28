//! Affinity hooks: hooks that live only as long as a Zenject container.
//!
//! Both hooks target `PauseController.Pause` at [`Location::GAME_CORE`], so
//! they only run during a level.
#![cfg(target_os = "android")]

mod common;

use std::sync::atomic::{AtomicU32, Ordering};

use lapiz_rs::{
    Location, affinity_hook,
    libil2cpp::{Il2CppObject, unsafe_impl_reference_type},
};
use tracing::{error, info};

common::example_mod!("lapiz-example-affinity", "0.1.0");

/// Pauses and resumes a level.
#[repr(C)]
pub struct PauseController {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for PauseController.object => PauseController);

impl PauseController {
    /// `public void Pause()`. Hooks targeting it by path are type-checked.
    #[allow(non_snake_case)]
    pub fn Pause(this: &mut PauseController) {
        this.object.invoke_void("Pause", ()).unwrap();
    }
}

/// The level's setup, bound in every GameCore container.
#[repr(C)]
pub struct GameplayCoreSceneSetupData {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for GameplayCoreSceneSetupData.object => GameplayCoreSceneSetupData);

static PAUSES: AtomicU32 = AtomicU32::new(0);

/// Logs each pause with the level's setup data.
// Target by name: namespace ("" is global), class, method.
#[affinity_hook(
    "", "PauseController", "Pause",
    mod_id = &MOD_INFO.id,
    after = "some-hud-mod",
)]
#[inject(GameplayCoreSceneSetupData)]
fn log_pause(this: &mut PauseController) {
    info!("paused; setup data at {:p}", log_pause.injected().get_pointer());
    log_pause.original(this)
}

/// Counts pauses in the current level. Runs last, next to the original.
#[affinity_hook(PauseController::Pause, mod_id = &MOD_INFO.id, final)]
fn count_pauses(this: &mut PauseController) {
    let count = PAUSES.fetch_add(1, Ordering::Relaxed) + 1;
    info!("pause #{count} this level");
    count_pauses.original(this)
}

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    if let Err(e) = install() {
        error!("installing hooks failed: {e}");
    }
}

fn install() -> lapiz_rs::Result<()> {
    zenjector()?.install(Location::GAME_CORE, |container| {
        PAUSES.store(0, Ordering::Relaxed);
        for result in [log_pause.install(container), count_pauses.install(container)] {
            if let Err(e) = result {
                error!("binding a hook failed: {e}");
            }
        }
    })
}
