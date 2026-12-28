//! Prefab redecoration: change a prefab before Zenject instantiates it.
//!
//! This is the Rust version of Lapiz's `Beatmap::BasicNoteRegistration`: it
//! takes the prefab in `BeatmapObjectsInstaller._normalBasicNotePrefab` and
//! shrinks it, so every normal note in a level spawns at 80% size. Lapiz
//! copies the prefab before redecorating, so the game's own prefab is never
//! changed.
//!
//! Lapiz ships one registration per prefab field (see its
//! `objects/Beatmap.hpp` and `objects/Multiplayer.hpp`); any of those field
//! names and container types work the same way here.
#![cfg(target_os = "android")]

mod common;

use lapiz_rs::{
    Location, RedecoratorRegistration,
    libil2cpp::{Gc, Il2CppObject, RefType, unsafe_impl_reference_type, unsafe_impl_value_type},
};
use tracing::{error, info};

common::example_mod!("lapiz-example-redecorate", "0.1.0");

/// The prefab type: a normal note.
#[repr(C)]
pub struct GameNoteController {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for GameNoteController.object => GameNoteController);

/// The type whose field holds the prefab.
#[repr(C)]
pub struct BeatmapObjectsInstaller {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for BeatmapObjectsInstaller.object => BeatmapObjectsInstaller);

#[repr(C)]
pub struct Transform {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for Transform.object => UnityEngine.Transform);

/// A C# struct: declared field for field, and passed by value.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Vector3 {
    x: f32,
    y: f32,
    z: f32,
}
unsafe_impl_value_type!(in lapiz_rs::libil2cpp for Vector3 => UnityEngine.Vector3);

/// The prefab field on `BeatmapObjectsInstaller`, as in Lapiz's
/// `BasicNoteRegistration`.
const NORMAL_NOTE_PREFAB: &str = "_normalBasicNotePrefab";
const NOTE_SCALE: f32 = 0.8;

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    if let Err(e) = install() {
        error!("registering the redecorator failed: {e}");
    }
}

fn install() -> lapiz_rs::Result<()> {
    // Register from a player container, as SiraUtil and Lapiz mods do; Lapiz
    // binds the registration into that container's parent.
    zenjector()?.install(Location::PLAYER, |container| {
        let registration = RedecoratorRegistration::register::<GameNoteController, BeatmapObjectsInstaller, _>(
            container,
            NORMAL_NOTE_PREFAB,
            0,    // priority: higher runs first
            true, // chain: let lower-priority redecorators run too
            shrink,
        );
        if let Err(e) = registration {
            error!("registering the note redecorator failed: {e}");
        }
    })
}

/// The redecorator: gets the copied prefab and returns the prefab to use.
fn shrink(mut prefab: Gc<GameNoteController>) -> Gc<GameNoteController> {
    if let Some(note) = prefab.as_mut() {
        match set_scale(note, NOTE_SCALE) {
            Ok(()) => info!("note prefab scaled to {NOTE_SCALE}"),
            Err(e) => error!("could not scale the note prefab: {e:?}"),
        }
    }
    prefab
}

fn set_scale(note: &mut GameNoteController, scale: f32) -> lapiz_rs::libil2cpp::Result<()> {
    let transform: &mut Transform = note.as_object_mut().invoke("get_transform", ())?;
    let scale = Vector3 { x: scale, y: scale, z: scale };
    transform.as_object_mut().invoke_void("set_localScale", (scale,))
}
