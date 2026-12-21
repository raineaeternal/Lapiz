#include "tests.hpp"

#include <atomic>
#include <string_view>

#include "capi/lapiz_c.h"

namespace {
    constexpr std::string_view modId = "test-lapiz-capi";
    constexpr std::string_view version = "0.0.0";

    LapizZenjector* GetZenjector() {
        return lapiz_zenjector_get(modId.data(), modId.size(), version.data(), version.size(), 0);
    }

    std::atomic_int drops = 0;
    void CountDrop(LapizInstallFn*) { drops++; }

    std::atomic_bool menuInstalled = false;
    void OnMenuInstall(LapizInstallFn*, LapizDiContainer* container) {
        if (!container) {
            LOG_FAIL("C API install callback got a null container");
        } else if (!menuInstalled.exchange(true)) {
            LOG_OK("C API install callback ran at Menu");
        }
    }
}

TEST(capi_zenjector_get_is_stable) {
    auto first = GetZenjector();
    auto second = GetZenjector();
    if (!first || first != second) {
        LOG_FAIL("lapiz_zenjector_get returned {} then {}", fmt::ptr(first), fmt::ptr(second));
        return;
    }
    LOG_OK("lapiz_zenjector_get returns the same zenjector per mod");
}

TEST(capi_failure_reports_error_and_drops_callback) {
    drops = 0;
    LapizInstallCallback callback{.invoke = OnMenuInstall, .user_data = nullptr, .drop = CountDrop};
    if (lapiz_zenjector_install(nullptr, LAPIZ_LOCATION_MENU, callback)) {
        LOG_FAIL("lapiz_zenjector_install accepted a null zenjector");
        return;
    }
    auto error = lapiz_last_error();
    if (!error || std::string_view(error) != "zenjector is null") {
        LOG_FAIL("unexpected lapiz_last_error: {}", error ? error : "(null)");
        return;
    }
    if (drops != 1) {
        LOG_FAIL("callback was dropped {} times, expected once", drops.load());
        return;
    }
    LOG_OK("C API failure sets lapiz_last_error and drops the callback");
}

TEST(capi_install_at_menu) {
    LapizInstallCallback callback{.invoke = OnMenuInstall, .user_data = nullptr, .drop = nullptr};
    if (!lapiz_zenjector_install(GetZenjector(), LAPIZ_LOCATION_MENU, callback)) {
        LOG_FAIL("lapiz_zenjector_install failed: {}", lapiz_last_error());
        return;
    }
    if (lapiz_last_error()) {
        LOG_FAIL("lapiz_last_error is set after a successful call");
        return;
    }
    LOG_OK("lapiz_zenjector_install queued a Menu install");
}

TEST(capi_injected_slot_starts_empty) {
    auto slot = lapiz_injected_slot_new();
    if (!slot || lapiz_injected_slot_get(slot)) {
        LOG_FAIL("new injected slot is null or not empty");
        return;
    }
    LOG_OK("lapiz_injected_slot_new returns an empty slot");
}
