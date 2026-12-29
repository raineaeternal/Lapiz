# Lapiz

Quest (Android/il2cpp) Beat Saber mod library exposing Zenject DI utilities to other mods. See `README.md` for the public-facing pitch.

## Build

CMake + Ninja, targeting `arm64-v8a` via the Android NDK. Run `qpm2 restore` to generate `toolchain.json`. CMake needs an NDK path, resolved in this order: `-DCMAKE_ANDROID_NDK`, `./ndkpath.txt`, `$ANDROID_NDK_HOME`, `$ANDROID_NDK_LATEST_HOME`.

```sh
export ANDROID_NDK_HOME=/path/to/ndk
cmake -S . -B build -G Ninja -DCMAKE_BUILD_TYPE=RelWithDebInfo
cmake --build build
```

Builds two shared library targets (see `CMakeLists.txt`'s `shared_setup()` function):
- `lapiz` (`liblapiz.so`) — the real mod, built from `src/**/*.cpp` excluding `src/test/`.
- `test-lapiz` (`libtest-lapiz.so`) — an on-device test mod, built from `src/test/*.cpp`, linked against `lapiz`.

## Testing

Modeled on `beatsaber-hook`'s `src/tests` pattern. Lives entirely in `src/test/`:
- `tests.hpp` — `TEST(name)` registers a function into a global `tests` vector (via `__attribute__((constructor))`); `LOG_OK`/`LOG_FAIL` wrap the existing `INFO`/`ERROR` logging macros.
- `main.cpp` — the `test-lapiz` mod's own `setup`/`late_load` exports; `late_load()` runs every registered `TEST()`, catching exceptions per-test.
- Test files freely use Lapiz's affinity hook macros (`MAKE_AFFINITY_HOOK`, `MAKE_AFFINITY_HOOK_INJECTED`) and can install them onto a live Zenject container from inside a `TEST()` — see `gamecore_hook_test.cpp`.
- `mod.tests.json` packages `test-lapiz` as its own installable qmod, bundling the locally-built `liblapiz.so` directly as a `modFiles` entry (not a qpm dependency/download) so it always runs against the build you just made. Zip it with `qpm2 s tests` (`qpm2.json`).
- These are **on-device** tests: no host-side test runner exists or is practical, since everything depends on live il2cpp/Zenject game state. Compiling + linking is the only thing verifiable off-device; actually observing pass/fail requires deploying to a Quest and reading logcat.

### `Zenjector::Get()` self-initializes — don't add your own init boilerplate

`Lapiz::Zenject::Zenjector::Get()` (`src/zenject/Zenjector.cpp`) calls `extern "C" void load();` internally before doing anything else. That symbol resolves at the dynamic-linker level to the *one* `load()` exported by `liblapiz.so` (guarded by a `loaded` bool, so it's a no-op after the first call), which runs `Hooks::InstallHooks()`, `i2c::functions::initialize()`, and `custom_types::Register::AutoRegister()`.

Practical implications:
- Any code in *any* mod loaded alongside `lapiz` (e.g. `test-lapiz`) can call `Zenjector::Get()->Install(...)` safely from anywhere — a `TEST()` run during `late_load()`, a hook body, whatever — without needing its own `load()` export or manual `AutoRegister()`/`initialize()` calls first. Order relative to the real Lapiz mod's own `load()` doesn't matter.
- Don't add `i2c::functions::initialize()` + `custom_types::Register::AutoRegister()` to a secondary mod target's own `load()` "just in case" — it's redundant. `AutoRegister()` drains a single process-wide pending-registration list; every loaded mod's `.so` already added its custom types to that list at `dlopen` time (before any mod's `load()` runs), so whichever mod calls `AutoRegister()` first picks up everyone's types.

## C API and Rust bindings

`shared/capi/lapiz_c.h` is a C API over Lapiz, implemented in `src/capi/lapiz_c.cpp` and exported from `liblapiz.so`. The Rust crate in `rust/` (`lapiz_rs`, plus the `macros/` proc-macro crate) is generated from that header and links `liblapiz.so`; it compiles no C++ itself.

- Treat the header as a stable ABI: add functions rather than changing existing ones. Mark each one `LAPIZ_EXPORT`, since Lapiz builds with `-fvisibility=hidden`.
- C API code that needs private C++ members goes through `Lapiz::CApi::Access`, which those classes befriend.
- C API calls catch C++ exceptions and report them through `lapiz_last_error()`. `src/test/capi_test.cpp` covers the error and callback-ownership paths.
- Lapiz has two executors. `Lapiz::Utilities::UnityMainThreadExecutor` is global: a step in Unity's player loop runs its static queue for all mods, through soft restarts. `ZenjectManager` binds the class lazily in the App container, before the zenjectors, which run in no fixed order. `MainThreadScopedExecutor` is one for each container and mod, which Zenject ticks and disposes. All mods also share the two player loop steps behind `lapiz_frame_wait`. Mods are built separately, so they may only pass each other opaque callbacks (`LapizRunnable`): never let one mod's Rust types reach another through `liblapiz.so`.
- `include/utilities/TaskQueue.hpp` uses no il2cpp, so it can be tested on a PC. `lapiz_raw::fake` in `rust/` mirrors it for the Rust host tests; change them together.
- `rust/` takes mod metadata as `scotland2_rs::ModInfo`, uses the game types of `bs_cordl`, and logs through `log` with paper2_log. Do not write our own versions of these. Lapiz is a mod that the modloader starts, so no mod calls its initialization, and nothing in the C API or `rust/` does it for them.
- Rust needs the nightly in `rust/rust-toolchain.toml`. Host `cargo test --workspace` needs qpm2 only for scotland2_rs, whose `build.rs` restores its headers. For Android, `LAPIZ_LIB_DIR=../build` links the `liblapiz.so` you just built; otherwise `build.rs` restores the Lapiz version in `rust/qpm2.json`, so bump that with the root version when the C API changes.

```sh
cd rust
cargo test --workspace --all-features
LAPIZ_LIB_DIR=../build cargo ndk -t arm64-v8a clippy --workspace --all-targets --all-features -- -D warnings
LAPIZ_LIB_DIR=../build cargo ndk -t arm64-v8a build --release --examples --features tokio
```

## Known WIP gaps (branch `feat/affinity`)

The affinity-hook system (`shared/affinity/`) is new and under-exercised — several latent bugs have only surfaced once code actually instantiated the relevant templates or ran the relevant methods for the first time (e.g. `AffinityHookBuilder::install()`, `HookHandle::Initialize`/`Dispose`). If you touch this area and hit a compile error in code you didn't write, check whether it's simply the first real caller of that path before assuming it's something you broke.
