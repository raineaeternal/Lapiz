//! Generates bindings for Lapiz's C API (`../shared/capi/lapiz_c.h`) and, on
//! Android, links `liblapiz.so`.
//!
//! `liblapiz.so` comes from `LAPIZ_LIB_DIR` if set (relative paths are from
//! this directory, so `../build` after building Lapiz), otherwise from
//! `qpm2 restore` of the Lapiz version in `qpm2.json`.

use quest_build_helper::qpm;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=LAPIZ_LIB_DIR");
    println!("cargo:rerun-if-env-changed=CARGO_NDK_SYSROOT_PATH");

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let is_android = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android");

    generate_bindings(&manifest.join("../shared/capi/lapiz_c.h"), &out, is_android)?;

    if cfg!(feature = "link") && is_android {
        let libs = match env::var_os("LAPIZ_LIB_DIR") {
            Some(dir) => {
                // The examples link paper, from Lapiz's own restore.
                println!("cargo:rustc-link-search=native={}", manifest.join("../extern/libs").display());
                manifest.join(dir)
            }
            None => qpm::restore(&manifest, true)?.join("extern/libs"),
        };
        link(&libs)?;
    }
    Ok(())
}

/// The header is plain C and only includes stdint/stddef/stdbool, so this
/// works for any target.
fn generate_bindings(header: &Path, out: &Path, is_android: bool) -> Result<(), Box<dyn std::error::Error>> {
    if !header.is_file() {
        return Err(format!("{} not found; lapiz_rs must be built inside the Lapiz repo", header.display()).into());
    }
    let mut builder = bindgen::Builder::default()
        .generate_cstr(true)
        .header(header.to_str().ok_or("non-UTF-8 header path")?)
        .allowlist_function("lapiz_.*")
        .allowlist_type("Lapiz.*|Il2Cpp.*")
        .allowlist_var("LAPIZ_.*")
        // il2cpp types come from libil2cpp and game types from bs_cordl, instead of opaque bindgen structs.
        .blocklist_type(
            "Il2CppClass|Il2CppObject|Il2CppArray|Il2CppReflectionType|MethodInfo\
             |LapizDiContainer|LapizSceneDecoratorContext|LapizInjectContext|LapizFromBinder\
             |LapizScopeConcreteIdArgConditionCopyNonLazyBinder\
             |LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder\
             |LapizGameObjectCreationParameters|LapizTransform|LapizSaberModelController\
             |LapizInstallFn|LapizMutateFn|LapizInstantiatedFn|LapizSaberFactoryFn|LapizRedecorateFn",
        )
        .raw_line("pub use ::libil2cpp::{Il2CppClass, Il2CppObject, Il2CppReflectionType, MethodInfo};")
        .raw_line("/// `System.Object[]`, as Lapiz's `ArrayW<System::Object*>`.")
        .raw_line("pub type Il2CppArray = ::libil2cpp::Il2CppArray<::libil2cpp::Il2CppObject>;")
        .raw_line(
            "pub use crate::zenject::{DiContainer as LapizDiContainer, \
             SceneDecoratorContext as LapizSceneDecoratorContext, InjectContext as LapizInjectContext, \
             FromBinder as LapizFromBinder, \
             ScopeConcreteIdArgConditionCopyNonLazyBinder as LapizScopeConcreteIdArgConditionCopyNonLazyBinder, \
             NameTransformScopeConcreteIdArgConditionCopyNonLazyBinder as \
             LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder, \
             GameObjectCreationParameters as LapizGameObjectCreationParameters};",
        )
        .raw_line("pub use ::bs_cordl::UnityEngine::Transform as LapizTransform;")
        .raw_line("pub use ::bs_cordl::GlobalNamespace::SaberModelController as LapizSaberModelController;")
        // Rust values that the shim only passes back, so that both sides use
        // typed pointers instead of void*.
        .raw_line(
            "pub use crate::callback::{InstallFn as LapizInstallFn, MutateFn as LapizMutateFn, \
             InstantiatedFn as LapizInstantiatedFn, SaberFactoryFn as LapizSaberFactoryFn, \
             RedecorateFn as LapizRedecorateFn};",
        )
        .prepend_enum_name(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));

    // Without `async` these Rust types do not exist, and bindgen makes opaque ones.
    if cfg!(feature = "async") {
        builder = builder
            .blocklist_type(
                "LapizTask|LapizMainThreadExecutor|LapizTaskSignal\
                 |LapizIEnumerator|LapizEnumeratorState",
            )
            .raw_line("pub use ::bs_cordl::System::Threading::Tasks::Task as LapizTask;")
            .raw_line("pub use ::bs_cordl::System::Collections::IEnumerator as LapizIEnumerator;")
            .raw_line(
                "pub use crate::{coroutine::enumerator::State as LapizEnumeratorState, \
                 signal::Signal as LapizTaskSignal, \
                 task::executor::MainThreadExecutor as LapizMainThreadExecutor};",
            );
    }

    if is_android && let Some(sysroot) = env::var_os("CARGO_NDK_SYSROOT_PATH") {
        builder = builder.clang_arg(format!("--sysroot={}", Path::new(&sysroot).display()));
    }

    let dir = out.join("qpm");
    fs::create_dir_all(&dir)?;
    builder.generate()?.write_to_file(dir.join("bindings.rs"))?;
    Ok(())
}

fn link(libs: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let lib = libs.join("liblapiz.so");
    if !lib.is_file() {
        return Err(format!("{} is missing; build Lapiz or check qpm2.json", lib.display()).into());
    }
    println!("cargo:rerun-if-changed={}", lib.display());
    println!("cargo:rustc-link-search=native={}", libs.display());
    println!("cargo:rustc-link-lib=dylib=lapiz");
    Ok(())
}
