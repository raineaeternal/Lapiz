//! Async tasks that move between the Unity main thread, C# and Tokio.
//!
//! * [`measure_data_folder`] starts on the main thread and awaits Tokio for the
//!   slow part.
//! * [`watch_frame_rate`] lives on Tokio and visits the main thread for each
//!   Unity call.
//! * [`log_level`] is the simple case: a hook spawns a task on the main thread,
//!   which awaits one of the game's own `Task<bool>`s.
//! * [`log_render_time`] waits for the end of a frame, first by itself and then
//!   through a Unity coroutine. See the `coroutines` example for a coroutine that
//!   awaits Tokio.
//!
//! Each `async fn` reads top to bottom, and changes context where it awaits
//! work that runs elsewhere. It then resumes where it was, with its local
//! variables, so no callbacks or channels are needed.
//!
//! Needs the `tokio` feature. Without the Tokio parts, `lapiz_rs::task` works
//! with no features enabled.
#![cfg(target_os = "android")]

mod common;

use std::{
    fs,
    future::Future,
    io,
    path::Path,
    time::{Duration, Instant},
};

use lapiz_rs::{
    Location, affinity_hook,
    bs_cordl::{
        GlobalNamespace::{BeatmapLevelDataVersion, StandardLevelDetailViewController},
        System::Threading::CancellationToken,
        UnityEngine::{Application, Time},
    },
    coroutine::{self, StartCoroutine},
    libil2cpp::{NonNullGc, SafePtr},
    task::{self, UnityExecutor, MainThreadExecutor, TaskExt},
};
use tokio::{runtime::Handle, time};
use tracing::{error, info, warn};

common::example_mod!("lapiz-example-async-tasks", "0.1.0");

/// Any error, from Rust, Tokio or C#. `Send`, so that tasks can return it.
type Result<T = (), E = Box<dyn std::error::Error + Send + Sync>> = std::result::Result<T, E>;

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    if let Err(e) = install() {
        error!("installing failed: {e}");
    }
}

fn install() -> Result {
    let zenjector = zenjector()?;
    let tokio = task::tokio_builder().worker_threads(2).build()?;

    // The App container lives as long as the game, and so do its tasks. The
    // callback owns the Tokio runtime, which keeps that running too.
    zenjector.install(Location::APP, move |container| {
        let main = match UnityExecutor::install(container) {
            Ok(main) => main,
            Err(e) => return error!("binding the executor failed: {e}"),
        };

        main.spawn(log_errors(measure_data_folder(tokio.handle().clone())));
        tokio.spawn(log_errors(watch_frame_rate(main)));
    })?;

    zenjector.install(Location::MENU, |container| {
        // Finds the App container's executor, or binds one here if there is
        // none, so that the hook can inject it.
        if let Err(e) = UnityExecutor::install(container) {
            return error!("binding the executor failed: {e}");
        }
        if let Err(e) = show_level.install(container) {
            error!("binding the hook failed: {e}");
        }
    })?;

    Ok(())
}

/// Logs the size of the game's data folder. Spawned on the main thread.
async fn measure_data_folder(tokio: Handle) -> Result {
    // Tokio: let the game finish starting. `task::sleep` would work without
    // Tokio, but goes through C#, and calls into IL2CPP have overhead.
    tokio
        .spawn(async { time::sleep(Duration::from_secs(5)).await })
        .await?;

    // Main thread, where Unity calls belong.
    let folder = Application::get_persistentDataPath()?.to_string()?;

    // Tokio: walking the folder would freeze the game, so do it on a thread
    // for blocking work. The first `?` is for a panic, the second for I/O.
    let path = folder.clone();
    let bytes = tokio
        .spawn_blocking(move || folder_size(path.as_ref()))
        .await??;

    // Main thread again.
    let frame = Time::get_frameCount()?;
    info!("frame {frame}: {folder} holds {} MiB", bytes >> 20);
    Ok(())
}

/// Logs the average frame rate every minute. Spawned on Tokio.
async fn watch_frame_rate(main: UnityExecutor) -> Result {
    let mut ticks = time::interval(Duration::from_secs(60));
    let mut last = None;
    loop {
        // Tokio: waiting here costs the game nothing.
        let now = ticks.tick().await;

        // Main thread, for this one call. On a timeout the future is dropped,
        // which cancels the call.
        let count = main.run(async { Time::get_frameCount() });
        // wrap in a timeout so that if the main thread is busy, we don't wait forever
        let count = time::timeout(Duration::from_secs(2), count).await;
        let Ok(frame) = count else {
            warn!("the main thread is busy; trying again next minute");
            continue;
        };
        // The first `?` ends the task once the executor's container is gone.
        let frame = frame??;

        // Tokio again.
        if let Some((last_time, last_frame)) = last.replace((now, frame)) {
            let seconds = (now - last_time).as_secs_f64();
            info!("{:.0} frames per second", f64::from(frame - last_frame) / seconds);
        }
    }
}

/// Runs when the menu shows the details of a level the player owns.
#[affinity_hook("", "StandardLevelDetailViewController", "ShowOwnedContent", mod_id = &MOD_INFO.id)]
#[inject(MainThreadExecutor)]
fn show_level(this: &mut StandardLevelDetailViewController) {
    show_level.original(this);

    // `this` is only borrowed for the call, so root it for the task.
    let view = SafePtr::new(this);
    let main = show_level.injected().executor();
    main.spawn(log_errors(log_level(view.clone())));
    main.spawn(log_errors(log_render_time(view)));
}

/// Logs whether the shown level's data is on the headset.
async fn log_level(mut view: SafePtr<StandardLevelDetailViewController>) -> Result {
    // Null until a level is selected. Rooted because it is used after the
    // `.await`: only a `SafePtr` keeps its object alive.
    let level = NonNullGc::new(view._beatmapLevel).ok_or("no level is selected")?;
    let level = SafePtr::new(level);

    let token = CancellationToken::get_None()?;
    let exists = view
        ._beatmapLevelsModel
        .CheckBeatmapLevelDataExistsAsync(level.levelID, BeatmapLevelDataVersion::Original, token)
        .as_task()
        .await?;

    // The game kept running meanwhile, so check that the answer still matters.
    if view._beatmapLevel != level.as_gc() {
        info!("another level was selected first");
        return Ok(());
    }
    info!("{}: level data present: {exists}", &*level.songName);
    Ok(())
}

/// Logs how long a frame takes from its update until it is rendered, measured in
/// two ways. Both should give about the same time in the same frame.
async fn log_render_time(mut view: SafePtr<StandardLevelDetailViewController>) -> Result {
    // Let the wait below be set up, and start at an update.
    coroutine::yield_now().await;
    let start = Instant::now();

    // A coroutine on the view waits for what C# can `yield return`. It starts now
    // and runs beside this task. The clock is read inside it, at that moment.
    let coroutine = view.run_coroutine(async move {
        coroutine::wait_for_end_of_frame().await?;
        let frame = Time::get_frameCount().map_err(|e| e.to_string())?;
        Result::<_>::Ok((frame, start.elapsed()))
    });

    // The task itself needs no coroutine for this, and no object.
    task::wait_for_end_of_frame().await?;
    info!("task: frame {} rendered after {:?}", Time::get_frameCount()?, start.elapsed());

    // The first `?` is for a coroutine that Unity stopped, the second for its
    // own error.
    let (frame, elapsed) = coroutine.await??;
    info!("coroutine: frame {frame} rendered after {elapsed:?}");
    Ok(())
}

/// Logs the error of a task that nobody awaits, which would otherwise be lost.
async fn log_errors(task: impl Future<Output = Result>) {
    if let Err(e) = task.await {
        error!("task failed: {e}");
    }
}

/// The total size of the files in `folder`. Blocks.
fn folder_size(folder: &Path) -> io::Result<u64> {
    let mut bytes = 0;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        // Does not follow symlinks, so this cannot loop.
        let metadata = entry.metadata()?;
        bytes += if metadata.is_dir() {
            folder_size(&entry.path())?
        } else {
            metadata.len()
        };
    }
    Ok(bytes)
}
