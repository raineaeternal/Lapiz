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

// The global executor, like C#'s UniTask: a step in Unity's player loop runs its queue
// once per frame, until the game exits. It belongs to no container, so its work also
// survives a soft restart. The queue is static, and an object only exists once somebody
// injects this class.
DECLARE_CLASS_CODEGEN(Lapiz::Utilities, UnityMainThreadExecutor, System::Object) {
    DECLARE_DEFAULT_CTOR();

    public:
        // Any thread may call this. Throws if Lapiz could not add to the player loop.
        static std::shared_ptr<TaskQueue> Queue();
        // Makes the class injectable from the App container. Does not create an object.
        static void Bind(::Zenject::DiContainer* container);
};

// A mod's own executor in one container. Zenject ticks it, and drops its work when the
// container is disposed.
DECLARE_CLASS_CODEGEN_INTERFACES(Lapiz::Utilities, MainThreadScopedExecutor, System::Object, ::Zenject::ITickable*, ::System::IDisposable*) {
    DECLARE_DEFAULT_CTOR();
    DECLARE_SIMPLE_DTOR();
    DECLARE_OVERRIDE_METHOD_MATCH(void, Tick, &::Zenject::ITickable::Tick);
    DECLARE_OVERRIDE_METHOD_MATCH(void, Dispose, &::System::IDisposable::Dispose);

    public:
        // Shared with the handles that mods hold, which can outlive this object.
        std::shared_ptr<TaskQueue> queue;

        // The mod's executor in exactly this container. Binds it on first use.
        static MainThreadScopedExecutor* Get(::Zenject::DiContainer* container, std::string_view mod_id);
};

namespace Lapiz::Utilities::PlayerLoop {
    // The step that runs after each physics step, where Unity resumes WaitForFixedUpdate.
    FrameStep& FixedUpdate();
    // The step that runs once a frame is rendered.
    FrameStep& EndOfFrame();
    // Adds Lapiz's steps to Unity's player loop, unless they are there. Main thread only.
    void Install();
    // Throws if the steps are not in Unity's player loop.
    void RequireInstalled();
}
