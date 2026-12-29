#include "utilities/MainThreadExecutor.hpp"

#include <algorithm>
#include <functional>
#include <stdexcept>
#include <string>

#include "custom-types/delegate.hpp"
#include "System/Type.hpp"
#include "UnityEngine/LowLevel/PlayerLoop.hpp"
#include "UnityEngine/LowLevel/PlayerLoopSystem.hpp"
#include "UnityEngine/PlayerLoop/FixedUpdate.hpp"
#include "UnityEngine/PlayerLoop/PostLateUpdate.hpp"
#include "Zenject/ConcreteIdBinderGeneric_1.hpp"
#include "Zenject/DiContainer.hpp"
#include "Zenject/FromBinderNonGeneric.hpp"
#include "Zenject/ScopeConcreteIdArgConditionCopyNonLazyBinder.hpp"

#include "utilities/logging.hpp"

DEFINE_TYPE(Lapiz::Utilities, MainThreadExecutor);

namespace Lapiz::Utilities {
namespace {
    using UnityEngine::LowLevel::PlayerLoopSystem;

    // Stops the GC while C++ stores objects in other objects without the write
    // barriers that an incremental collection relies on.
    class GcPause {
        bool const paused = !i2c::functions::gc_is_disabled();

    public:
        GcPause() {
            if (paused) i2c::functions::gc_disable();
        }
        GcPause(GcPause const&) = delete;
        ~GcPause() {
            if (paused) i2c::functions::gc_enable();
        }
    };

    bool is_step(PlayerLoopSystem const& system, Il2CppClass const* type) {
        return system.type && i2c::functions::class_from_system_type(
                                  reinterpret_cast<Il2CppReflectionType*>(system.type)) == type;
    }

    // Inserts a call to `step` after `anchor`, a direct child of one of the phases in
    // `loop`, unless Lapiz has one there already.
    void insert_after(PlayerLoopSystem& loop, Il2CppClass const* anchor, void (*step)()) {
        // Profilers show the type. It is also how Lapiz finds its own steps.
        auto* own_type = i2c::class_of<MainThreadExecutor*>();
        for (auto& phase : loop.subSystemList) {
            auto systems = phase.subSystemList;
            if (!systems) continue;
            for (size_t i = 0; i < systems.size(); i++) {
                if (!is_step(systems[i], anchor)) continue;
                // Another mod may have put something in between.
                for (auto& system : systems) {
                    if (is_step(system, own_type)) return;
                }
                std::function<void()> call = step;
                // Unity calls the last two if they are not null, and the default
                // constructor leaves them uninitialized.
                PlayerLoopSystem added(
                    reinterpret_cast<System::Type*>(i2c::get_system_type(own_type)),
                    /*subSystemList=*/nullptr,
                    custom_types::MakeDelegate<UnityEngine::LowLevel::PlayerLoopSystem_UpdateFunction*>(call),
                    /*updateFunction=*/System::IntPtr(nullptr),
                    /*loopConditionFunction=*/System::IntPtr(nullptr));

                ArrayW<PlayerLoopSystem> longer(systems.size() + 1);
                std::copy_n(systems.begin(), i + 1, longer.begin());
                longer[i + 1] = added;
                std::copy(systems.begin() + i + 1, systems.end(), longer.begin() + i + 2);
                phase.subSystemList = longer;
                return;
            }
        }
        throw std::runtime_error(std::string("the player loop has no ") + anchor->name);
    }

    // Never destroyed, because Unity may call the steps until the game exits.
    FrameStep& fixed_update = *new FrameStep();
    FrameStep& end_of_frame = *new FrameStep();

    // Executor ticks since the last end of a frame. Normally one per executor.
    // Only the main thread uses it.
    int ticks = 0;

    // More than there are executors, so that this only triggers when the steps are
    // gone. Looking for them is slow, so do not do it every frame.
    constexpr int max_ticks = 60;

    // Why the steps are not in the player loop, or empty if they are.
    std::mutex error_lock;
    std::string install_error = "waiting for a moment in the frame needs an installed MainThreadExecutor";

    void run_fixed_update() { fixed_update.Run(); }

    void run_end_of_frame() {
        ticks = 0;
        end_of_frame.Run();
    }

    // Adds what is missing. Takes effect on the next frame. Main thread only.
    void insert_steps() {
        namespace Phases = UnityEngine::PlayerLoop;
        GcPause pause;
        // A copy, so nothing changes until SetPlayerLoop.
        auto loop = UnityEngine::LowLevel::PlayerLoop::GetCurrentPlayerLoop();
        if (!loop.subSystemList) throw std::runtime_error("the player loop is empty");
        insert_after(loop, i2c::class_of<Phases::FixedUpdate_ScriptRunDelayedFixedFrameRate>(), run_fixed_update);
        insert_after(loop, i2c::class_of<Phases::PostLateUpdate_PlayerSendFrameComplete>(), run_end_of_frame);
        UnityEngine::LowLevel::PlayerLoop::SetPlayerLoop(loop);
    }

    // If this fails, the waits give the error. The executor works without the steps.
    void install_player_loop() {
        std::string error;
        try {
            insert_steps();
        } catch (std::exception const& e) {
            error = e.what();
        } catch (...) {
            error = "unknown C++ exception";
        }
        if (!error.empty()) ERROR("Adding steps to the player loop failed: {}", error);
        std::lock_guard guard(error_lock);
        install_error = std::move(error);
    }
}

    // The player loop belongs to the whole game, so another mod can replace it with a
    // copy that lacks Lapiz's steps. Then nothing resets `ticks`.
    void MainThreadExecutor::Tick() {
        if (++ticks > max_ticks) {
            ticks = 0;
            install_player_loop();
        }
        // The work may dispose the container, which must not free the queue under it.
        auto current = queue;
        current->Run();
    }

    void MainThreadExecutor::Dispose() { queue->Close(); }

    MainThreadExecutor* MainThreadExecutor::Resolve(::Zenject::DiContainer* container) {
        if (!container->HasBinding<MainThreadExecutor*>()) return nullptr;
        return container->Resolve<MainThreadExecutor*>();
    }

    MainThreadExecutor* MainThreadExecutor::Install(::Zenject::DiContainer* container) {
        if (auto* existing = Resolve(container)) return existing;
        auto* executor = MainThreadExecutor::New_ctor();
        executor->queue = std::make_shared<TaskQueue>();
        container->BindInterfacesAndSelfTo<MainThreadExecutor*>()->FromInstance(executor)->AsCached()->NonLazy();
        install_player_loop();
        return executor;
    }

    FrameStep& PlayerLoop::FixedUpdate() { return fixed_update; }
    FrameStep& PlayerLoop::EndOfFrame() { return end_of_frame; }

    void PlayerLoop::RequireInstalled() {
        std::lock_guard guard(error_lock);
        if (!install_error.empty()) throw std::runtime_error(install_error);
    }
}
