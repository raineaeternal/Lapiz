# lapiz_rs

Rust bindings for [Lapiz](https://github.com/raineaeternal/lapiz), the Zenject utility library for Beat Saber on Quest. Laid out like [scotland2_rs](https://github.com/QuestPackageManager/scotland2_rs).

```toml
lapiz_rs = { git = "https://github.com/raineaeternal/lapiz" }
```

## How it works

Lapiz's API is C++: its exported functions take `std::function`, `std::string` and cordl types, which Rust cannot build. So there are three layers:

1. **Lapiz's C API**: [`shared/capi/lapiz_c.h`](../shared/capi/lapiz_c.h), implemented in [`src/capi/lapiz_c.cpp`](../src/capi/lapiz_c.cpp) and exported from `liblapiz.so`. It wraps callbacks in `std::function` and catches C++ exceptions, so none cross into Rust.
2. **`lapiz_rs::lapiz_raw`**: bindgen output for `lapiz_c.h`.
3. **The crate root**: typed wrappers (`Zenjector`, `Location`, `SaberModelRegistration`, `RedecoratorRegistration`, `ObjectStateContainer`, `extensions`, `affinity`) built on quest-hook-rs's [`libil2cpp`](https://github.com/QuestPackageManager/quest-hook-rs), which the crate re-exports as `lapiz_rs::libil2cpp`. Where Lapiz's C++ API takes a template parameter, the Rust API takes a `libil2cpp::Type`, and Lapiz's compile-time constraints (such as "is a `Zenject.IInstaller`") become runtime checks that return `Err`. The Zenject types Lapiz passes around (`zenject::DiContainer` and friends) are libil2cpp reference types, so you can call their C# methods through libil2cpp.

`build.rs` generates the bindings from the header in this repo. When building for Android it also links `liblapiz.so`, which it gets from `qpm2 restore` of the Lapiz version in [`qpm2.json`](qpm2.json). On other targets it only generates bindings, so `cargo check`, `cargo doc` and the unit tests work on a desktop without qpm2.

## Requirements

- `qpm2` on `PATH`, or set `QPM2_PATH` (Android only)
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
LAPIZ_LIB_DIR=../build cargo ndk -t arm64-v8a build --release --examples
```

Changing the C API means editing `shared/capi/lapiz_c.h`, `src/capi/lapiz_c.cpp` and the wrappers here together. Keep the header ABI-stable: add functions instead of changing existing ones.

## Usage

```rust
use lapiz_rs::{Location, Zenjector};

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    let zenjector = Zenjector::get("my-mod", "0.1.0", 0).unwrap();
    zenjector
        .install(Location::MENU, |container| {
            // `container` is a `&mut zenject::DiContainer`.
        })
        .unwrap();

    // C++: zenjector->Install<MyInstaller*>(Location::Menu);
    zenjector.install_installer::<MyInstaller>(Location::MENU, None).unwrap();

    // C++: zenjector->Mutate<SomeView*>("contract", ...);
    zenjector
        .mutate::<SomeView, _>("contract", |_context, view| {
            // `view` is a `&mut SomeView`.
        })
        .unwrap();
}
```

`MyInstaller` and `SomeView` are your own libil2cpp types, declared with `unsafe_impl_reference_type!`. Saber and redecorator registrations take the container they bind into, so they are created and bound in one call:

```rust
zenjector.install(Location::PLAYER, |container| {
    SaberModelRegistration::from_type::<MySaberModel>(container, 10).unwrap();
})?;
```

## Examples

Each file in `examples/` is a complete mod that uses scotland2_rs for `setup` and logs to logcat (`adb logcat -s <mod id>`):

| Example | Shows |
| --- | --- |
| [`zenjector`](examples/zenjector.rs) | Install callbacks at a `Location` and next to a game installer, `expose` and `mutate` on the gameplay HUD, and calling C# methods on the container through libil2cpp |
| [`affinity`](examples/affinity.rs) | Two hooks on `PauseController.Pause` that exist only during a level: one with `#[inject(T)]`, one targeted by path and marked `final` |
| [`redecorate`](examples/redecorate.rs) | Lapiz's `BasicNoteRegistration` in Rust: shrink every normal note's prefab, passing a `Vector3` to C# |

```sh
cargo ndk -t arm64-v8a build --release --examples
# target/aarch64-linux-android/release/examples/lib<name>.so
```

The examples only build for Android.

### Affinity hooks

Affinity hooks install when their container is ready and uninstall when it is disposed. `#[affinity_hook]` works like quest-hook-rs's `#[hook]` and maps to `MAKE_AFFINITY_HOOK`:

```rust
use lapiz_rs::affinity_hook;

#[affinity_hook("", "PauseController", "Pause", after = "other-mod")]
#[inject(GameplayCoreSceneSetupData)] // optional: MAKE_AFFINITY_HOOK_INJECTED
fn pause(this: &mut PauseController) {
    let setup = pause.injected(); // Gc<GameplayCoreSceneSetupData>
    pause.original(this)
}

zenjector.install(Location::GAME_CORE, |container| {
    pause.install(container).unwrap();
})?;
```

- Target a method by `"Namespace", "Class", "Method"` or by path (`PauseController::Pause`), which is type-checked at compile time.
- Options: `before = ...`, `after = ...`, `final`, `mod_id = ...` and `version = ...`. `mod_id` and `version` default to the package's.
- Write the C# signature, `this` first. `install` checks it against the method, like `MAKE_AFFINITY_HOOK_MATCH`. The trailing `MethodInfo*` is handled for you.
- If flamingo refuses the hook when Zenject installs it, Lapiz aborts the game.
- quest-hook-rs hooks share flamingo's ordering with affinity hooks when quest-hook-rs uses its `flamingo` backend.

### Callbacks

- Callbacks must be `Fn + Send + Sync + 'static`: Lapiz keeps them for the life of the process. A panic inside one aborts the game.
- Callbacks receive references (`&mut DiContainer`, `&mut T`) or `libil2cpp::Gc<T>` for values they hand back, never raw pointers.

## Not covered

- `MainThreadScheduler::Schedule`: not exported from `liblapiz.so`.

## License

MIT, like the rest of Lapiz. See [LICENSE](../LICENSE).
