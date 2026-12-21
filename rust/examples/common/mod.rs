//! Shared by every example: the scotland2 `setup` entry point, the mod's
//! zenjector, and logging to paper.

/// Declares the mod: `MOD_INFO`, the scotland2 `setup` export (which also
/// starts logging), and `zenjector()`, which returns this mod's zenjector.
macro_rules! example_mod {
    ($id:literal, $version:literal) => {
        static MOD_INFO: ::std::sync::LazyLock<::scotland2_rs::ModInfo> =
            ::std::sync::LazyLock::new(|| ::scotland2_rs::ModInfo {
                id: $id.to_string(),
                version: $version.to_string(),
                version_long: 0,
            });

        #[unsafe(no_mangle)]
        extern "C" fn setup(mod_info: &mut ::scotland2_rs::scotland2_raw::CModInfo) {
            *mod_info = MOD_INFO.clone().into();
            common::init_logging($id);
        }

        /// This mod's zenjector. Lapiz keys it by the id and version given to
        /// scotland2 in `setup`.
        fn zenjector() -> ::lapiz_rs::Result<::lapiz_rs::Zenjector> {
            ::lapiz_rs::Zenjector::get(&MOD_INFO.id, &MOD_INFO.version, MOD_INFO.version_long as u64)
        }
    };
}
pub(crate) use example_mod;

/// Sends `tracing` output to the paper logger, tagged with the mod id.
/// Scotland2 initializes paper, which writes to
/// `/sdcard/ModData/{game_id}/logs2/` and to logcat; read the latter with
/// `adb logcat -s <mod id>`.
pub fn init_logging(tag: &str) {
    paper2_tracing::init_paper_tracing(Some(tag.to_string()))
        .expect("failed to install the paper tracing subscriber");
}
