# lapiz_rs

Rust bindings for [Lapiz](https://github.com/raineaeternal/lapiz), the Zenject utility library for Beat Saber on Quest. Laid out like [scotland2_rs](https://github.com/QuestPackageManager/scotland2_rs).

```toml
lapiz_rs = { git = "https://github.com/raineaeternal/lapiz" }
```

## How it works

Lapiz's API is C++: its exported functions take `std::function`, `std::string` and cordl types, which Rust cannot build. So there are three layers:

1. **Lapiz's C API**: [`shared/capi/lapiz_c.h`](../shared/capi/lapiz_c.h), implemented in [`src/capi/lapiz_c.cpp`](../src/capi/lapiz_c.cpp) and exported from `liblapiz.so`. It wraps callbacks in `std::function` and catches C++ exceptions, so none cross into Rust.
2. **`lapiz_rs::lapiz_raw`**: bindgen output for `lapiz_c.h`.
3. **The crate root**: typed wrappers (`Zenjector`, `Location`, `SaberModelRegistration`, `RedecoratorRegistration`, `ObjectStateContainer`, `extensions`, `affinity`) built on quest-hook-rs's [`libil2cpp`](https://github.com/QuestPackageManager/quest-hook-rs), which the crate re-exports as `lapiz_rs::libil2cpp`. Where Lapiz's C++ API takes a template parameter, the Rust API takes a `libil2cpp::Type`, and Lapiz's compile-time constraints (such as "is a `Zenject.IInstaller`") are the traits in `class`, checked at compile time too. Game types, such as `zenject::DiContainer`, are those of [`bs_cordl`](https://github.com/QuestPackageManager/bs-cordl-rust), which the crate re-exports too, so you can call their C# methods. Lapiz is a mod that the modloader starts, so your mod has nothing to initialize.

`build.rs` generates the bindings from the header in this repo. When building for Android it also links `liblapiz.so`, which it gets from `qpm2 restore` of the Lapiz version in [`qpm2.json`](qpm2.json). On other targets it only generates bindings, so `cargo check`, `cargo doc` and the unit tests work on a desktop. scotland2_rs, which has `ModInfo`, still runs `qpm2 restore` there, unless `SCOTLAND2_EXTERN_DIR` names an existing `extern`.

## Requirements

- `qpm2` on `PATH`, or set `QPM2_PATH`
- the Android NDK in `ANDROID_NDK_HOME` (`qpm2 ndk resolve` installs the pinned one)
- [`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk) and the `aarch64-linux-android` Rust target
- nightly Rust: `rust-toolchain.toml` pins the same nightly as quest-hook-rs, whose `libil2cpp` uses unstable features
- `libclang` for bindgen

```sh
cargo ndk -t arm64-v8a build --release   # or: qpm2 s build
```

### Working on Lapiz

To link against a Lapiz you built yourself instead of the released one, set `LAPIZ_LIB_DIR` to the directory holding `liblapiz.so`. Relative paths are from `rust/`:

```sh
cmake --build build                       # in the repo root
cd rust
LAPIZ_LIB_DIR=../build cargo ndk -t arm64-v8a build --release --examples --features tokio
```

Changing the C API means editing `shared/capi/lapiz_c.h`, `src/capi/lapiz_c.cpp` and the wrappers here together. Keep the header ABI-stable: add functions instead of changing existing ones.

## Features

| Feature | Effect |
| --- | --- |
| `link` (default) | Compiles the C shim and links Lapiz's shared libraries. Only takes effect on Android. |
| `async` (default) | The `task`, `coroutine` and `exception` modules, and the C# types they need in `bs_cordl`. Without it only `System.Exception` (used by `Error`) is generated. |
| `tokio` | `task::tokio_builder`, for a Tokio runtime whose threads are attached to IL2CPP. Implies `async`. |

## Usage

```rust
use lapiz_rs::{Location, ModInfo, Zenjector, scotland2_rs::scotland2_raw::CModInfo};

fn mod_info() -> ModInfo {
    ModInfo::new("my-mod".into(), "0.1.0".into(), 0)
}

#[unsafe(no_mangle)]
extern "C" fn setup(info: &mut CModInfo) {
    *info = mod_info().into_c();
}

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    let zenjector = Zenjector::get(&mod_info()).unwrap();
    zenjector
        .install(Location::MENU, |container| {
            // `container` is a `&mut zenject::DiContainer`.
        })
        .unwrap();

    // C++: zenjector->Install<MyInstaller*>(Location::Menu);
    zenjector.install_installer::<MyInstaller, _>(Location::MENU, None).unwrap();

    // C++: zenjector->Mutate<SomeView*>("contract", ...);
    zenjector
        .mutate::<SomeView, _>("contract", |_context, view| {
            // `view` is a `&mut SomeView`.
        })
        .unwrap();
}
```

`MyInstaller` and `SomeView` can be `bs_cordl` types, or your own, declared with `unsafe_impl_reference_type!` and a `Deref` to the base class (see `class`). The compiler finds the `_`. Saber and redecorator registrations take the container they bind into, so they are created and bound in one call:

```rust
zenjector.install(Location::PLAYER, |container| {
    SaberModelRegistration::from_type::<MySaberModel, _>(container, 10).unwrap();
})?;
```

## Async

Lapiz has two executors that run futures on the Unity main thread. Both give you a `UnityExecutor`, a handle that any thread may use and clone.

`UnityMainThreadExecutor` is global, like C#'s UniTask. Unity's player loop runs it for all mods until the game exits, so there is nothing to install:

```rust
use std::time::Duration;
use lapiz_rs::task::{self, UnityMainThreadExecutor};

UnityMainThreadExecutor::get()?.spawn(async {
    task::sleep(Duration::from_secs(2)).await?;
    // Still on the main thread, two seconds later.
    // With Tokio, prefer its timers (see below).
    Ok::<_, lapiz_rs::Error>(())
});
```

You can also inject it into an affinity hook. Zenject only makes the object once something does:

```rust
#[affinity_hook(PauseController::Pause)]
#[inject(UnityMainThreadExecutor)]
fn pause(this: &mut PauseController) {
    pause.injected().executor().spawn(async { /* ... */ });
    pause.original(this)
}
```

Its tasks also survive a soft restart. For work that must end with a container, such as a level's, `MainThreadScopedExecutor` gives your mod its own executor there. Zenject ticks it, and cancels its unfinished tasks when it disposes the container:

```rust
zenjector.install(Location::GAME_CORE, move |container| {
    let level = MainThreadScopedExecutor::get(container, &mod_info()).expect("no scoped executor");
    level.spawn(async { /* cancelled when the level ends */ });
})?;
```

Call `.as_task()` on a C# task to await it. It works on `Task`, `Task<T>`, `ValueTask` and `ValueTask<T>`, and directly on the `Result` that a `bs_cordl` method returns. A failed call, a null task, or a faulted or canceled one gives an `Err` with the C# exception:

```rust
use lapiz_rs::task::TaskExt;

Task::Delay_i32_2(500).as_task().await?;
let exists: bool = model.CheckBeatmapLevelDataExistsAsync(id, version, token).as_task().await?;
```

A plain `.await` on `Gc<Task>` is not possible: Rust only lets the crates that define `Gc` or `Task` implement `IntoFuture` for it.

The C# types come from the re-exported `lapiz_rs::bs_cordl`.

### Unity coroutines

`start_coroutine` runs an `async fn` as a coroutine of any `MonoBehaviour`, and `.await` does what `yield return` does in C#:

```rust
use lapiz_rs::coroutine::{self, CoroutineExt, StartCoroutine};

behaviour.start_coroutine(async move {
    coroutine::yield_now().await;               // yield return null
    coroutine::wait_for_end_of_frame().await?;  // yield return new WaitForEndOfFrame()
    coroutine::wait_for_fixed_update().await?;  // yield return new WaitForFixedUpdate()
    coroutine::wait_for_seconds(1.5).await?;    // yield return new WaitForSeconds(1.5f), in game time

    // Any other YieldInstruction, CustomYieldInstruction, AsyncOperation or IEnumerator.
    object.SomeCoroutine().as_coroutine().await
})?;
```

- **It belongs to the game object.** Unity stops it when the object is deactivated or destroyed, or by `StopCoroutine`. For work that should outlive an object, use a `UnityExecutor`.
- **The waits in `coroutine` only work in a coroutine**, one at a time. Anywhere else they give an `Err`.
- **It returns nothing.** An `Err` must be a C# exception or a `lapiz_rs::Error`, and Unity logs the original exception. For other errors, use `map_err(|e| Error::new(e.to_string()))`. For a value, use `run_coroutine`.
- **The type is checked at compile time**: `as_coroutine` exists only on types that convert to `YieldInstruction` or `IEnumerator`.

Coroutines and other async code can wait for each other:

```rust
// A coroutine that waits for I/O. The game keeps running.
behaviour.start_coroutine(async move {
    let bytes = tokio.spawn(download()).await.map_err(|e| Error::new(e.to_string()))?;
    coroutine::wait_for_end_of_frame().await?;
    show(bytes)
})?;

// An executor task that waits for a coroutine, and gets its output.
main.spawn(async move {
    let result = behaviour.run_coroutine(fade_out()).await?;
});
```

For the end of a frame or a physics step, a task needs no coroutine and no object. It continues at that moment, and several such waits can run at once:

```rust
main.spawn(async move {
    task::wait_for_end_of_frame().await?;
    let pixels = read_screen();
    tokio.spawn(save(pixels)).await?;
    task::wait_for_fixed_update().await
});
```

For these, Lapiz adds two steps to Unity's player loop, which all mods share, as C#'s UniTask does. If another mod replaces the player loop, Lapiz adds them again within about a second.

### Rust futures in C#

Futures also become C# objects that you can return from a hook or pass to the game:

```rust
use lapiz_rs::{coroutine::IntoIEnumerator, task::IntoIl2CppTask};

let coroutine = fade_out().into_ienumerator()?;  // IEnumerator

// Task<bool>. An `Err` faults it, with a C# exception or a `lapiz_rs::Error`.
let task = main.spawn(async { check_level().await }).into_il2cpp_task()?;
```

`into_il2cpp_task` works on any future, but runs it like a C# `async` method: at once, and then on whichever thread wakes it. Spawn it first, as above, to choose where it runs.

### With Tokio or another runtime

These futures work on any runtime. An executor task can await another runtime's join handle, and `UnityExecutor::run` goes the other way. The `tokio` feature adds a builder for a runtime that your mod owns. Unlike the executor, mods cannot share it, because each mod has its own copy of Tokio:

```rust
let tokio = task::tokio_builder().worker_threads(2).build()?;

zenjector.install(Location::APP, move |_| {
    let main = UnityMainThreadExecutor::get().expect("no main-thread executor");
    tokio.spawn(async move {
        let bytes = download().await;
        main.run(async move { show(bytes) }).await
    });
})?;
```

- **Prefer Rust over IL2CPP.** Calls into C# have overhead, so use your runtime's timers and I/O instead of `task::sleep` and C#'s. From a main-thread task, wait with `tokio.spawn(async { tokio::time::sleep(duration).await }).await?`. The `async` block matters: `tokio::time::sleep` panics when called outside a Tokio runtime.
- **Attach threads that call IL2CPP**, including those that await a `CSharpTask`. `tokio_builder` does this, as does `.il2cpp_threads()` (from `TokioBuilderExt`) on your own Tokio builder; on another runtime, call `libil2cpp::thread::attach` when each thread starts.
- **Use Unity APIs on the main thread only**, through `UnityExecutor::run` or `UnityExecutor::spawn`.
- **Hold C# objects across an `.await` in a `SafePtr<T>`.** A `Gc<T>` can be null and does not keep its object alive. Where null is possible, check with `NonNullGc::new`: dereferencing null panics, which aborts the game.

## Examples

Each file in `examples/` is a complete mod that uses scotland2_rs for `setup` and logs to paper through `log` and paper2_log, which also reaches logcat (`adb logcat -s <mod id>`). Everything but the `setup` export and logging compiles on any target, so `cargo check --examples` works on a desktop; building the mods themselves needs Android (below).

| Example | Shows |
| --- | --- |
| [`zenjector`](examples/zenjector.rs) | Install callbacks at a `Location` and next to a game installer, `expose` and `mutate` on the gameplay HUD, and calling C# methods on the container |
| [`affinity`](examples/affinity.rs) | Two hooks on `PauseController.Pause` that exist only during a level: one with `#[inject(T)]`, one targeted by path and marked `final` |
| [`redecorate`](examples/redecorate.rs) | Lapiz's `BasicNoteRegistration` in Rust: shrink every normal note's prefab, passing a `Vector3` to C# |
| [`async_tasks`](examples/async_tasks.rs) | `async fn`s that switch between the main thread and Tokio at each `.await`, and awaiting one of the game's own `Task<bool>`s from a hook that injects the executor. Also waits for the end of a frame, with and without a coroutine. Needs `--features tokio` |
| [`coroutines`](examples/coroutines.rs) | Unity coroutines as `async fn`s, started on one of the game's views: waiting for the end of a frame, a physics step, game time, an `AsyncOperation` and another coroutine. One waits for file I/O on Tokio. Also turns futures into an `IEnumerator` and a `Task`. Needs `--features tokio` |

```sh
cargo ndk -t arm64-v8a build --release --examples --features tokio
# target/aarch64-linux-android/release/examples/lib<name>.so
```

### Affinity hooks

Affinity hooks install when their container is ready and uninstall when it is disposed. `#[affinity_hook]` works like quest-hook-rs's `#[hook]` and maps to `MAKE_AFFINITY_HOOK`:

```rust
use lapiz_rs::affinity_hook;

#[affinity_hook(PauseController::Pause, after = "other-mod")]
#[inject(GameplayCoreSceneSetupData)] // optional: MAKE_AFFINITY_HOOK_INJECTED
fn pause(this: &mut PauseController) {
    let setup = pause.injected(); // Gc<GameplayCoreSceneSetupData>
    pause.original(this)
}

zenjector.install(Location::GAME_CORE, |container| {
    pause.install(container).unwrap();
})?;
```

- Target a method by path (`PauseController::Pause`), which checks the signature at compile time as quest-hook-rs's `#[hook]` does. `method = "Name"` gives the C# name of an overload or constructor. `#[untyped]`, `untyped_return` and `unchecked` skip parts of the check.
- Or target it by `"Namespace", "Class", "Method"`, which is only checked when the hook installs.
- Options: `before = ...`, `after = ...`, `final`, `mod_id = ...` and `version = ...`. `mod_id` and `version` default to the package's.
- Write the C# signature, `this` first. `install` checks it against the method, like `MAKE_AFFINITY_HOOK_MATCH`. The trailing `MethodInfo*` is handled for you.
- C# exceptions pass through the hook to its caller, for example from `original`. This needs the `unwind` panic strategy, which is Rust's default. A Rust panic that would leave the hook aborts the game.
- If flamingo refuses the hook when Zenject installs it, Lapiz aborts the game.
- quest-hook-rs hooks share flamingo's ordering with affinity hooks when quest-hook-rs uses its `flamingo` backend.

### Callbacks

- Callbacks must be `Fn + Send + Sync + 'static`: Lapiz keeps them for the life of the process. A panic inside one aborts the game.
- Callbacks receive references (`&mut DiContainer`, `&mut T`) or `libil2cpp::Gc<T>` for values they hand back, never raw pointers.

## License

MIT, like the rest of Lapiz. See [LICENSE](../LICENSE).
