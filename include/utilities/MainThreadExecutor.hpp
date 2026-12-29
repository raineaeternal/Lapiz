#pragma once

#include <memory>
#include <string_view>

#include "custom-types/macros.hpp"
#include "System/IDisposable.hpp"
#include "System/Object.hpp"
#include "Zenject/ITickable.hpp"

#include "utilities/TaskQueue.hpp"

namespace Zenject {
    class DiContainer;
}

// Runs the work in its queue once per frame, until the container it is bound into is
// disposed. Lapiz binds one into the App container, which all mods share and can
// inject. Mods can add their own to a container with a shorter life.
DECLARE_CLASS_CODEGEN_INTERFACES(Lapiz::Utilities, MainThreadExecutor, System::Object, ::Zenject::ITickable*, ::System::IDisposable*) {
    DECLARE_DEFAULT_CTOR();
    DECLARE_SIMPLE_DTOR();
    DECLARE_OVERRIDE_METHOD_MATCH(void, Tick, &::Zenject::ITickable::Tick);
    DECLARE_OVERRIDE_METHOD_MATCH(void, Dispose, &::System::IDisposable::Dispose);

    public:
        // Shared with the handles that mods hold, which can outlive this object.
        std::shared_ptr<TaskQueue> queue;

        // Binds the shared executor into the App container, before any mod installs.
        static void InstallShared(::Zenject::DiContainer* container);
        // The shared executor, from the App container or a child of it. Throws if
        // there is none.
        static MainThreadExecutor* Shared(::Zenject::DiContainer* container);
        // The mod's own executor in exactly this container. Binds it on first use.
        static MainThreadExecutor* Scoped(::Zenject::DiContainer* container, std::string_view mod_id);

    private:
        static MainThreadExecutor* Make();
};

namespace Lapiz::Utilities::PlayerLoop {
    // The step that runs after each physics step, where Unity resumes WaitForFixedUpdate.
    FrameStep& FixedUpdate();
    // The step that runs once a frame is rendered.
    FrameStep& EndOfFrame();
    // Throws if the steps are not in Unity's player loop.
    void RequireInstalled();
}
