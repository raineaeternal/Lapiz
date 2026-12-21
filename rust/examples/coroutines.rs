//! Unity coroutines as `async fn`s.
//!
//! A hook starts coroutines on the view that shows a level's details, with
//! `.await` where C# has `yield return`:
//!
//! * [`log_frame_time`]: `null` and `new WaitForEndOfFrame()`.
//! * [`log_physics_steps`]: `new WaitForFixedUpdate()`.
//! * [`free_unused_assets`]: `new WaitForSeconds()`, an `AsyncOperation` that
//!   Unity returned, and another coroutine.
//! * [`count_files`] mixes in Tokio: a coroutine that waits for I/O, without
//!   holding up the game. See the `async_tasks` example for a task that waits for
//!   the end of a frame.
//!
//! As in C#, they stop when the player leaves the view, because Unity then
//! deactivates its game object. For work that should outlive an object, use a
//! task, as `async_tasks` does.
//!
//! Needs the `tokio` feature, for `count_files`.
#![cfg(target_os = "android")]

mod common;

use std::{fmt::Display, fs, sync::LazyLock, time::Instant};

use lapiz_rs::{
    Error, Location, Result, affinity_hook,
    bs_cordl::{
        GlobalNamespace::StandardLevelDetailViewController,
        UnityEngine::{Application, Resources, Time},
    },
    coroutine::{self, CoroutineExt, IntoIEnumerator, StartCoroutine},
    task::{self, IntoIl2CppTask, TaskExt},
};
use tokio::runtime::Runtime;
use tracing::{error, info};

common::example_mod!("lapiz-example-coroutines", "0.1.0");

/// Lives as long as the game. The hook is the first to use it, and by then
/// IL2CPP has started.
static TOKIO: LazyLock<Runtime> =
    LazyLock::new(|| task::tokio_builder().worker_threads(1).build().expect("no Tokio runtime"));

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    if let Err(e) = install() {
        error!("installing failed: {e}");
    }
}

fn install() -> Result<()> {
    zenjector()?.install(Location::MENU, |container| {
        if let Err(e) = show_level.install(container) {
            error!("binding the hook failed: {e}");
        }
    })
}

/// Runs when the menu shows the details of a level the player owns.
#[affinity_hook("", "StandardLevelDetailViewController", "ShowOwnedContent", mod_id = &MOD_INFO.id)]
fn show_level(this: &mut StandardLevelDetailViewController) {
    show_level.original(this);
    if let Err(e) = start(this) {
        error!("starting the coroutines failed: {e}");
    }
}

/// They take turns on the main thread. If one gives an `Err`, Unity logs it. For
/// one that came from C#, that is the original exception.
fn start(view: &mut StandardLevelDetailViewController) -> Result<()> {
    view.start_coroutine(log_frame_time())?;
    view.start_coroutine(log_physics_steps())?;
    view.start_coroutine(free_unused_assets())?;
    view.start_coroutine(count_files())?;
    Ok(())
}

/// Logs how long one frame takes from its update until Unity has rendered it.
async fn log_frame_time() -> Result<()> {
    // `yield return null`: the next frame's update.
    coroutine::yield_now().await;
    let start = Instant::now();

    // Still the same frame, once it is rendered. This is where to read the
    // screen, for example.
    coroutine::wait_for_end_of_frame().await?;
    info!("rendered {:?} after the update", start.elapsed());
    Ok(())
}

/// Logs which frames the next physics steps run in. Unity runs them at a fixed
/// rate, so a frame can have none, one or several.
async fn log_physics_steps() -> Result<()> {
    for step in 1..=5 {
        coroutine::wait_for_fixed_update().await?;
        info!("physics step {step} ran in frame {}", Time::get_frameCount()?);
    }
    Ok(())
}

/// Counts what is in the game's data folder, on another thread.
async fn count_files() -> Result<()> {
    let folder = Application::get_persistentDataPath()?.to_string_lossy();
    let start = Time::get_frameCount()?;

    // Tokio: reading here instead would freeze the game. Meanwhile, the
    // coroutine yields null. The first `?` is for a panic, the second for I/O.
    let files = TOKIO.spawn_blocking(move || fs::read_dir(folder).map(Iterator::count));
    let files = files.await.map_err(rust_error)?.map_err(rust_error)?;

    // Main thread again, in the coroutine, so Unity's waits still work.
    coroutine::wait_for_end_of_frame().await?;
    info!("{files} files; the game drew {} frames meanwhile", Time::get_frameCount()? - start);
    Ok(())
}

/// Frees assets that nothing uses, if the player stays on the level.
async fn free_unused_assets() -> Result<()> {
    // Game time, which `Time.timeScale` slows down or stops.
    coroutine::wait_for_seconds(3.0).await?;

    // Unity does this in the background and returns an `AsyncOperation`.
    // `as_coroutine` waits for that and anything else a coroutine can yield.
    let start = Time::get_frameCount()?;
    Resources::UnloadUnusedAssets().as_coroutine().await?;
    info!("freed unused assets in {} frames", Time::get_frameCount()? - start);

    // Such as the `IEnumerator` of one of the game's coroutines. This one is
    // Rust, and would work just as well as an argument to a C# method.
    log_frame_time().into_ienumerator()?.as_coroutine().await?;

    // Likewise a C# `Task<int>`, which a hook could return to the game. Without
    // an executor it runs right here, as far as its first `.await`. If Unity
    // threw an exception, the task would fault with that same exception.
    let task = async { Time::get_frameCount() };
    let frame = task.into_il2cpp_task()?.as_task().await?;
    info!("a C# task returned frame {frame}");
    Ok(())
}

/// Errors from C# convert with `?`. Those from Rust libraries need a C# form.
fn rust_error(e: impl Display) -> Error {
    Error::new(e.to_string())
}
