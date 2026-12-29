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

namespace {
    std::atomic_int runs = 0;
    void CountRun(void*) { runs++; }
    std::atomic_int runnableDrops = 0;
    void CountRunnableDrop(void*) { runnableDrops++; }

    void EndOfFrameReached(void*) { LOG_OK("lapiz_frame_wait ran at the end of the frame"); }
    void EndOfFrameDropped(void*) { LOG_FAIL("lapiz_frame_wait dropped its work"); }

    void ExecutorRan(void*) {
        LOG_OK("the executor ran pushed work");
        LapizRunnable wait{.run = EndOfFrameReached, .drop = EndOfFrameDropped, .user_data = nullptr};
        if (!lapiz_frame_wait(LAPIZ_FRAME_END, wait)) LOG_FAIL("lapiz_frame_wait failed: {}", lapiz_last_error());
    }
    void ExecutorDropped(void*) { LOG_FAIL("the executor dropped pushed work"); }

    std::atomic_bool executorsTested = false;
    void UseExecutors(LapizInstallFn*, LapizDiContainer* container) {
        if (executorsTested.exchange(true)) return;
        // Lapiz binds it, so it is there without any mod's help.
        auto shared = lapiz_executor_shared(container);
        if (!shared || shared != lapiz_executor_shared(container)) {
            LOG_FAIL("no shared executor: {}", lapiz_last_error() ? lapiz_last_error() : "it changed");
            return;
        }
        LOG_OK("Lapiz has a shared executor");

        auto scoped = lapiz_executor_scoped(container, modId.data(), modId.size());
        auto other = lapiz_executor_scoped(container, "other-mod", 9);
        if (!scoped || !other || scoped == shared || scoped == other ||
            scoped != lapiz_executor_scoped(container, modId.data(), modId.size()) ||
            shared != lapiz_executor_shared(container)) {
            LOG_FAIL("scoped executors are not separate for each mod");
            return;
        }
        LOG_OK("each mod has its own scoped executor");

        for (auto executor : {shared, scoped}) {
            auto queue = lapiz_executor_queue(executor);
            lapiz_task_queue_push(queue, {.run = ExecutorRan, .drop = ExecutorDropped, .user_data = nullptr});
            // What was pushed still runs.
            lapiz_task_queue_free(queue);
        }
    }
}

TEST(capi_executor) {
    LapizInstallCallback callback{.invoke = UseExecutors, .user_data = nullptr, .drop = nullptr};
    if (!lapiz_zenjector_install(GetZenjector(), LAPIZ_LOCATION_MENU, callback)) {
        LOG_FAIL("lapiz_zenjector_install failed: {}", lapiz_last_error());
    }
}

TEST(capi_frame_wait_rejects_unknown_moments) {
    runs = 0;
    runnableDrops = 0;
    LapizRunnable runnable{.run = CountRun, .drop = CountRunnableDrop, .user_data = nullptr};
    if (lapiz_frame_wait(1000, runnable) || !lapiz_last_error() || runs != 0 || runnableDrops != 1) {
        LOG_FAIL("lapiz_frame_wait accepted an unknown moment, or did not drop its work once");
        return;
    }
    LOG_OK("lapiz_frame_wait rejects unknown moments and drops the work");
}
