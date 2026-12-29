#include "utilities/PlayerLoop.hpp"

#include <algorithm>
#include <atomic>
#include <functional>
#include <stdexcept>
#include <string>

#include "custom-types/delegate.hpp"
#include "System/Type.hpp"
#include "UnityEngine/LowLevel/PlayerLoop.hpp"
#include "UnityEngine/LowLevel/PlayerLoopSystem.hpp"
#include "UnityEngine/PlayerLoop/FixedUpdate.hpp"
#include "UnityEngine/PlayerLoop/PostLateUpdate.hpp"
#include "UnityEngine/PlayerLoop/Update.hpp"

#include "utilities/logging.hpp"
#include "utilities/MainThreadExecutor.hpp"

namespace Lapiz::Utilities {
namespace {
    using UnityEngine::LowLevel::PlayerLoopSystem;

    bool is_step(PlayerLoopSystem const& system, Il2CppClass const* type) {
        return system.type && i2c::functions::class_from_system_type(
                                  reinterpret_cast<Il2CppReflectionType*>(system.type)) == type;
    }

    // Inserts a call to `step` after `anchor`, a direct child of one of the phases in
    // `loop`.
    void insert_after(PlayerLoopSystem& loop, Il2CppClass const* anchor, void (*step)()) {
        // Profilers show the type.
        auto* own_type = i2c::class_of<UnityMainThreadExecutor*>();
        for (auto& phase : loop.subSystemList) {
            auto systems = phase.subSystemList;
            if (!systems) continue;
            for (size_t i = 0; i < systems.size(); i++) {
                if (!is_step(systems[i], anchor)) continue;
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

    std::atomic_bool failed = false;

    void run_update() { UnityMainThreadExecutor::Queue()->Run(); }

    void run_fixed_update() { fixed_update.Run(); }

    void run_end_of_frame() { end_of_frame.Run(); }

    // Takes effect on the next frame. Main thread only.
    void insert_steps() {
        namespace Phases = UnityEngine::PlayerLoop;
        // A copy, so nothing changes until SetPlayerLoop.
        auto loop = UnityEngine::LowLevel::PlayerLoop::GetCurrentPlayerLoop();
        if (!loop.subSystemList) throw std::runtime_error("the player loop is empty");
        insert_after(loop, i2c::class_of<Phases::FixedUpdate_ScriptRunDelayedFixedFrameRate>(), run_fixed_update);
        insert_after(loop, i2c::class_of<Phases::Update_ScriptRunBehaviourUpdate>(), run_update);
        insert_after(loop, i2c::class_of<Phases::PostLateUpdate_PlayerSendFrameComplete>(), run_end_of_frame);
        UnityEngine::LowLevel::PlayerLoop::SetPlayerLoop(loop);
    }
}

    void PlayerLoop::Install() {
        try {
            insert_steps();
            return;
        } catch (std::exception const& e) {
            ERROR("Adding steps to the player loop failed: {}", e.what());
        } catch (...) {
            ERROR("Adding steps to the player loop failed: unknown C++ exception");
        }
        failed = true;
    }

    void PlayerLoop::RequireSteps() {
        if (failed) throw std::runtime_error("Lapiz could not add its steps to the player loop; see its log");
    }

    FrameStep& PlayerLoop::FixedUpdate() { return fixed_update; }
    FrameStep& PlayerLoop::EndOfFrame() { return end_of_frame; }
}
