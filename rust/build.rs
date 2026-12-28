use quest_build_helper::qpm;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// Shared libraries the shim links against. `lapiz` provides the API; the
/// others satisfy inline code from the beatsaber-hook, custom-types, paper and
/// flamingo headers that the shim instantiates (`Bind<T>()`, `New_ctor`,
/// logging, and affinity's `HookHandle::Install`).
const LINKED_LIBS: &[&str] = &["lapiz", "beatsaber-hook", "custom-types", "paper2_scotland2", "flamingo"];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=LAPIZ_QPM_DIR");
    println!("cargo:rerun-if-env-changed=CARGO_NDK_SYSROOT_PATH");
    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-changed=cshim/lapiz_c.h");
    println!("cargo:rerun-if-changed=cshim/lapiz_c.cpp");

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    // A directory that `qpm2 restore` ran in: it holds toolchain.json and extern/.
    let qpm_dir = match env::var_os("LAPIZ_QPM_DIR") {
        Some(path) => PathBuf::from(path),
        None => qpm::restore(&manifest, true)?,
    };

    generate_bindings(&manifest, &out)?;

    let is_android = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android");
    if cfg!(feature = "link") && is_android {
        let toolchain = Toolchain::load(&qpm_dir)?;
        compile_shim(&manifest, &toolchain)?;
        link(&toolchain)?;
    }
    Ok(())
}

/// Runs bindgen over the shim's C header. The header is plain C and only
/// includes stdint/stddef/stdbool, so this works for any target.
fn generate_bindings(manifest: &Path, out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = bindgen::Builder::default()
        .generate_cstr(true)
        .header(manifest.join("wrapper.h").to_str().unwrap())
        .clang_arg(format!("-I{}", manifest.display()))
        .allowlist_function("lapiz_.*|AutoRegister")
        .allowlist_type("Lapiz.*|Il2Cpp.*")
        .allowlist_var("LAPIZ_.*")
        // il2cpp types come from quest-hook-rs's libil2cpp, and the Zenject
        // types from crate::zenject, instead of opaque bindgen structs. All of
        // them are #[repr(C)]/#[repr(transparent)] over the C layouts.
        .blocklist_type(
            "Il2CppClass|Il2CppObject|Il2CppArray|Il2CppReflectionType|MethodInfo\
             |LapizDiContainer|LapizSceneDecoratorContext|LapizInjectContext|LapizFromBinder\
             |LapizScopeConcreteIdArgConditionCopyNonLazyBinder\
             |LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder\
             |LapizGameObjectCreationParameters",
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
        .prepend_enum_name(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android")
        && let Some(sysroot) = env::var_os("CARGO_NDK_SYSROOT_PATH")
    {
        builder = builder.clang_arg(format!("--sysroot={}", Path::new(&sysroot).display()));
    }

    let dir = out.join("qpm");
    fs::create_dir_all(&dir)?;
    builder.generate()?.write_to_file(dir.join("bindings.rs"))?;
    Ok(())
}

/// Include paths and flags that qpm2 computed for the restored packages.
struct Toolchain {
    includes: PathBuf,
    libs: PathBuf,
    include_paths: Vec<PathBuf>,
    system_includes: Vec<PathBuf>,
    cpp_flags: Vec<String>,
}

impl Toolchain {
    fn load(qpm_dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let path = qpm_dir.join("toolchain.json");
        println!("cargo:rerun-if-changed={}", path.display());
        let json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}. Run `qpm2 restore` first.", path.display()))?,
        )?;

        let resolve = |value: &serde_json::Value| -> PathBuf { qpm_dir.join(value.as_str().unwrap_or_default()) };
        let paths = |key: &str| -> Vec<PathBuf> {
            json["compileOptions"][key]
                .as_array()
                .map(|values| values.iter().map(resolve).collect())
                .unwrap_or_default()
        };

        Ok(Self {
            includes: resolve(&json["includeDir"]),
            libs: resolve(&json["libsDir"]),
            include_paths: paths("includePaths"),
            system_includes: paths("systemIncludes"),
            cpp_flags: json["compileOptions"]["cppFlags"]
                .as_array()
                .map(|flags| flags.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
        })
    }
}

/// Compiles cshim/lapiz_c.cpp with the NDK's clang++ (cargo-ndk exports it as
/// CXX_<target>) against the restored Lapiz headers.
fn compile_shim(manifest: &Path, toolchain: &Toolchain) -> Result<(), Box<dyn std::error::Error>> {
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("gnu++23")
        .pic(true)
        .warnings(false)
        .extra_warnings(false)
        .cpp_link_stdlib(None)
        .file(manifest.join("cshim/lapiz_c.cpp"))
        .include(manifest.join("cshim"))
        .include(&toolchain.includes)
        // Lapiz's own headers include each other relative to its root
        // (e.g. affinity/HookHandle.hpp includes "objects/...").
        .include(toolchain.includes.join("lapiz"));

    for path in &toolchain.include_paths {
        build.include(path);
    }
    for path in &toolchain.system_includes {
        build.flag(format!("-isystem{}", path.display()));
    }
    for flag in &toolchain.cpp_flags {
        build.flag(flag);
    }

    build
        .flag("-frtti")
        .flag("-fexceptions")
        .flag("-fdeclspec")
        .flag("-fvisibility=hidden")
        .flag_if_supported("-Wno-nontrivial-memcall")
        // Zenjector.hpp uses these as the default argument of Zenjector::Get.
        .define("MOD_ID", "\"lapiz_rs\"")
        .define("VERSION", format!("\"{}\"", env::var("CARGO_PKG_VERSION")?).as_str())
        .compile("lapiz_c");
    Ok(())
}

fn link(toolchain: &Toolchain) -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rustc-link-search=native={}", toolchain.libs.display());
    for lib in LINKED_LIBS {
        let file = toolchain.libs.join(format!("lib{lib}.so"));
        if !file.is_file() {
            return Err(format!("{} is missing; check qpm2.json dependencies", file.display()).into());
        }
        println!("cargo:rerun-if-changed={}", file.display());
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
    // The shim is C++; link the NDK's static libc++ like Quest mods do.
    println!("cargo:rustc-link-lib=c++_static");
    println!("cargo:rustc-link-lib=c++abi");
    Ok(())
}
