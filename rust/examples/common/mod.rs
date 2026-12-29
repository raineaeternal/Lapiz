//! Shared by every example: the mod's info and zenjector, the scotland2 `setup`
//! entry point, and, on Android only, paper logging. The rest compiles on any
//! target, so `cargo check` and rust-analyzer see it on a desktop.

/// Declares the mod: `MOD_INFO`, `zenjector()` and the scotland2 `setup` export,
/// which also starts logging.
macro_rules! example_mod {
    ($id:literal, $version:literal) => {
        static MOD_INFO: ::std::sync::LazyLock<::lapiz_rs::ModInfo> =
            ::std::sync::LazyLock::new(|| ::lapiz_rs::ModInfo::new($id.into(), $version.into(), 0));

        /// This mod's zenjector.
        fn zenjector() -> ::lapiz_rs::Result<::lapiz_rs::Zenjector> {
            ::lapiz_rs::Zenjector::get(&MOD_INFO)
        }

        #[unsafe(no_mangle)]
        extern "C" fn setup(mod_info: &mut ::lapiz_rs::scotland2_rs::scotland2_raw::CModInfo) {
            *mod_info = MOD_INFO.clone().into_c();
            common::init_logging(&MOD_INFO.id);
        }
    };
}
pub(crate) use example_mod;

/// Sends the `log` macros to paper, tagged with the mod id. Scotland2 initializes
/// paper, which writes to `/sdcard/ModData/{game_id}/logs2/` and to logcat; read
/// the latter with `adb logcat -s <mod id>`.
pub fn init_logging(tag: &str) {
    #[cfg(target_os = "android")]
    paper2_log::Paper2Logger::init_with_max_level(log::LevelFilter::Debug, Some(tag.to_owned()))
        .expect("nothing else in this library sets a logger");
    #[cfg(not(target_os = "android"))]
    let _ = tag;
}

// paper2_log leaves linking paper to the mod.
#[cfg(target_os = "android")]
#[link(name = "paper2_scotland2")]
unsafe extern "C" {}
