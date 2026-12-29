#pragma once

#include <memory>

#include "custom-types/macros.hpp"
#include "System/IDisposable.hpp"
#include "System/Object.hpp"
#include "Zenject/ITickable.hpp"

#include "utilities/TaskQueue.hpp"

namespace Zenject {
    class DiContainer;
}

// Runs the work in its queue once per frame, for every mod. It lives as long as the
// container it is bound into, and is injectable like any other binding.
DECLARE_CLASS_CODEGEN_INTERFACES(Lapiz::Utilities, MainThreadExecutor, System::Object, ::Zenject::ITickable*, ::System::IDisposable*) {
    DECLARE_DEFAULT_CTOR();
    DECLARE_SIMPLE_DTOR();
    DECLARE_OVERRIDE_METHOD_MATCH(void, Tick, &::Zenject::ITickable::Tick);
    DECLARE_OVERRIDE_METHOD_MATCH(void, Dispose, &::System::IDisposable::Dispose);

    public:
        // Shared with the handles that mods hold, which can outlive this object.
        std::shared_ptr<TaskQueue> queue;

        // The executor in `container` or its closest parent that has one, or null.
        static MainThreadExecutor* Resolve(::Zenject::DiContainer* container);
        // The same, but binds one into `container` if there is none.
        static MainThreadExecutor* Install(::Zenject::DiContainer* container);
};

namespace Lapiz::Utilities::PlayerLoop {
    // The step that runs after each physics step, where Unity resumes WaitForFixedUpdate.
    FrameStep& FixedUpdate();
    // The step that runs once a frame is rendered.
    FrameStep& EndOfFrame();
    // Throws if the steps are not in Unity's player loop.
    void RequireInstalled();
}
