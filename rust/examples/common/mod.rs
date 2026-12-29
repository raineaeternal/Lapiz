//! Shared by every example: the mod's metadata and zenjector, and, on
//! Android only, the scotland2 `setup` entry point and paper logging. The
//! rest of each example compiles on any target, so `cargo check` and
//! rust-analyzer see it on a desktop.

/// What the mod tells scotland2 and Lapiz about itself.
pub struct ModMeta {
    pub id: String,
    pub version: String,
    pub version_long: usize,
}

/// Declares the mod: `MOD_INFO` and `zenjector()`, plus, on Android, the
/// scotland2 `setup` export (which also starts logging).
macro_rules! example_mod {
    ($id:literal, $version:literal) => {
        static MOD_INFO: ::std::sync::LazyLock<common::ModMeta> =
            ::std::sync::LazyLock::new(|| common::ModMeta {
                id: $id.to_string(),
                version: $version.to_string(),
                version_long: 0,
            });

        /// This mod's zenjector. Lapiz keys it by the id and version given to
        /// scotland2 in `setup`.
        fn zenjector() -> ::lapiz_rs::Result<::lapiz_rs::Zenjector> {
            ::lapiz_rs::Zenjector::get(&MOD_INFO.id, &MOD_INFO.version, MOD_INFO.version_long as u64)
        }

        // scotland2 only loads the library on Android, so this is the only
        // piece that cannot compile (or have anything to say) elsewhere.
        #[cfg(target_os = "android")]
        #[unsafe(no_mangle)]
        extern "C" fn setup(mod_info: &mut ::scotland2_rs::scotland2_raw::CModInfo) {
            let meta = ::scotland2_rs::ModInfo {
                id: MOD_INFO.id.clone(),
                version: MOD_INFO.version.clone(),
                version_long: MOD_INFO.version_long,
            };
            *mod_info = meta.into();
            common::init_logging($id);
        }
    };
}
pub(crate) use example_mod;

/// Sends `tracing` output to the paper logger, tagged with the mod id.
/// Scotland2 initializes paper, which writes to
/// `/sdcard/ModData/{game_id}/logs2/` and to logcat; read the latter with
/// `adb logcat -s <mod id>`.
#[cfg(target_os = "android")]
pub fn init_logging(tag: &str) {
    paper2_tracing::init_paper_tracing(Some(tag.to_string()))
        .expect("failed to install the paper tracing subscriber");
}

// paper2_tracing leaves linking paper to the mod.
#[cfg(target_os = "android")]
#[link(name = "paper2_scotland2")]
unsafe extern "C" {}
