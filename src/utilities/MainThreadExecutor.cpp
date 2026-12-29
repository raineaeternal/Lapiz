#include "utilities/MainThreadExecutor.hpp"

#include <stdexcept>

#include "System/Type.hpp"
#include "Zenject/ConcreteIdBinderGeneric_1.hpp"
#include "Zenject/DiContainer.hpp"
#include "Zenject/FromBinderNonGeneric.hpp"
#include "Zenject/IdScopeConcreteIdArgConditionCopyNonLazyBinder.hpp"
#include "Zenject/InjectSources.hpp"
#include "Zenject/ScopeConcreteIdArgConditionCopyNonLazyBinder.hpp"

#include "utilities/PlayerLoop.hpp"

DEFINE_TYPE(Lapiz::Utilities, UnityMainThreadExecutor);
DEFINE_TYPE(Lapiz::Utilities, MainThreadScopedExecutor);

namespace Lapiz::Utilities {
    std::shared_ptr<TaskQueue> UnityMainThreadExecutor::Queue() {
        PlayerLoop::RequireSteps();
        // Never destroyed, because Unity may run it until the game exits.
        static auto& queue = *new std::shared_ptr<TaskQueue>(std::make_shared<TaskQueue>());
        return queue;
    }

    void MainThreadScopedExecutor::Tick() {
        // The work may dispose the container, which must not free the queue under it.
        auto current = queue;
        current->Run();
    }

    void MainThreadScopedExecutor::Dispose() { queue->Close(); }

    MainThreadScopedExecutor* MainThreadScopedExecutor::Get(::Zenject::DiContainer* container, std::string_view mod_id) {
        if (mod_id.empty()) throw std::invalid_argument("mod_id is empty");
        auto* type = reinterpret_cast<System::Type*>(i2c::get_system_type(i2c::class_of<MainThreadScopedExecutor*>()));
        auto* id = reinterpret_cast<System::Object*>(static_cast<System::String*>(StringW(mod_id)));
        // Local, because a parent's lives longer than this container.
        if (container->HasBindingId(type, id, ::Zenject::InjectSources::Local))
            return container->ResolveId<MainThreadScopedExecutor*>(id);

        auto* executor = MainThreadScopedExecutor::New_ctor();
        executor->queue = std::make_shared<TaskQueue>();
        // Only the class gets the id. Zenject finds what to tick and dispose without one.
        container->BindInstance(executor)->WithId(id)->AsCached();
        container->BindInterfacesTo<MainThreadScopedExecutor*>()->FromInstance(executor)->AsCached()->NonLazy();
        return executor;
    }
}
