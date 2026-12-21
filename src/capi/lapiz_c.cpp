// Implements capi/lapiz_c.h on top of Lapiz's C++ API.

#include "capi/lapiz_c.h"

#include <algorithm>
#include <exception>
#include <functional>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <string_view>
#include <utility>

#include "custom-types/coroutine.hpp"
#include "custom-types/delegate.hpp"
#include "custom-types/macros.hpp"
#include "custom-types/register.hpp"
#include "System/Action.hpp"
#include "System/Collections/IEnumerator.hpp"
#include "System/IDisposable.hpp"
#include "System/Object.hpp"
#include "System/Runtime/CompilerServices/TaskAwaiter.hpp"
#include "System/Threading/Tasks/Task.hpp"
#include "UnityEngine/LowLevel/PlayerLoop.hpp"
#include "UnityEngine/LowLevel/PlayerLoopSystem.hpp"
#include "UnityEngine/PlayerLoop/FixedUpdate.hpp"
#include "UnityEngine/PlayerLoop/PostLateUpdate.hpp"
#include "Zenject/ITickable.hpp"

#include "affinity/affinity.hpp"
#include "AttributeRegistration.hpp"
#include "objects/ObjectStateContainer.hpp"
#include "objects/RedecoratorRegistration.hpp"
#include "objects/TemplateRedecoratorRegistration.hpp"
#include "sabers/SaberModelRegistration.hpp"
#include "utilities/ZenjectExtensions.hpp"
#include "zenject/Location.hpp"
#include "zenject/Zenjector.hpp"

#include "Zenject/ConcreteIdBinderGeneric_1.hpp"
#include "Zenject/DiContainer.hpp"
#include "Zenject/FromBinderGeneric_1.hpp"
#include "Zenject/ScopeConcreteIdArgConditionCopyNonLazyBinder.hpp"
#include "System/Type.hpp"

using Lapiz::Zenject::Zenjector;
using Lapiz::Zenject::ZenjectorCallback;
using Lapiz::Objects::TemplateRedecoratorRegistration;

// The C API reaches members that C++ callers get through templates.
struct Lapiz::CApi::Access {
    static void install(Zenjector* zenjector, Il2CppClass* base, ZenjectorCallback callback) {
        zenjector->Install(base, std::move(callback));
    }
    static void install_installer(Zenjector* zenjector, Il2CppClass* installer, Lapiz::Zenject::Location location,
                                  ArrayW<System::Object*> parameters) {
        zenjector->Install(installer, location, parameters);
    }
    static void install_installer(Zenjector* zenjector, Il2CppClass* installer, Il2CppClass* base,
                                  ArrayW<System::Object*> parameters) {
        zenjector->Install(installer, base, parameters);
    }
    static void set_redecorate_call(TemplateRedecoratorRegistration* registration,
                                    std::function<System::Object*(System::Object*)> call) {
        registration->_redecorateCall = std::move(call);
    }
};

namespace {

using Lapiz::CApi::Access;

// ---- errors -----------------------------------------------------------------

thread_local std::string last_error;
thread_local bool has_error = false;

void clear_error() { has_error = false; }

void set_error(std::string message) {
    last_error = std::move(message);
    has_error = true;
}

// Runs `body`, turning any C++ exception into a stored error and `fallback`.
template <typename T, typename F>
T guarded(T fallback, F&& body) noexcept {
    clear_error();
    try {
        return body();
    } catch (std::exception const& e) {
        set_error(e.what());
    } catch (...) {
        set_error("unknown C++ exception");
    }
    return fallback;
}

template <typename T>
bool require(T* ptr, char const* name) {
    if (ptr) return true;
    set_error(std::string(name) + " is null");
    return false;
}

// ---- callbacks --------------------------------------------------------------
//
// std::function copies its target, so the C callback lives in a shared_ptr and
// `drop` runs when the last copy goes away. If Lapiz throws before keeping a
// copy, the callback is dropped on the way out, so ownership always transfers.

template <typename Callback>
struct Owned {
    Callback cb;
    explicit Owned(Callback cb) : cb(cb) {}
    Owned(Owned const&) = delete;
    Owned& operator=(Owned const&) = delete;
    ~Owned() {
        if (cb.drop) cb.drop(cb.user_data);
    }
};

template <typename Callback>
std::shared_ptr<Owned<Callback>> own(Callback cb) {
    return std::make_shared<Owned<Callback>>(cb);
}

ZenjectorCallback install_fn(LapizInstallCallback cb) {
    return [owned = own(cb)](::Zenject::DiContainer* container) {
        owned->cb.invoke(owned->cb.user_data, reinterpret_cast<LapizDiContainer*>(container));
    };
}

// Creates the il2cpp classes behind MainThreadExecutor and MakeDelegate, which
// are null until then.
void register_custom_types() {
    static std::once_flag once;
    std::call_once(once, [] { custom_types::Register::AutoRegister(); });
}

std::string_view view(char const* data, size_t len) {
    return data ? std::string_view(data, len) : std::string_view();
}

Lapiz::Zenject::Location location(LapizLocation value) {
    return static_cast<Lapiz::Zenject::Location>(value);
}

ArrayW<System::Object*> params(Il2CppArray* array) {
    return ArrayW<System::Object*>(static_cast<void*>(array));
}

Il2CppClass* klass(Il2CppClass const* k) { return const_cast<Il2CppClass*>(k); }

// Between a handle in lapiz_c.h and the C++ type it stands for.
template <typename T, typename Handle>
T* as(Handle* p) {
    return reinterpret_cast<T*>(p);
}

LapizSaberModelRegistrationWrapper* wrap(std::shared_ptr<Lapiz::Sabers::SaberModelRegistration> reg) {
    return reinterpret_cast<LapizSaberModelRegistrationWrapper*>(
        Lapiz::Sabers::SaberModelRegistrationWrapper::Make(std::move(reg)));
}

using SaberFactoryFn = std::function<GlobalNamespace::SaberModelController*()>;

SaberFactoryFn saber_factory_fn(LapizSaberModelFactory cb) {
    return [owned = own(cb)]() {
        return as<GlobalNamespace::SaberModelController>(owned->cb.invoke(owned->cb.user_data));
    };
}

// Lapiz::Objects::Registration::RegisterRedecorator / SaberModelRegistration
// binding: Bind<T>().FromInstance(value).AsCached() on `container`.
template <typename T>
void bind_instance(::Zenject::DiContainer* container, T value) {
    container->Bind<T>()->FromInstance(value)->AsCached();
}

}  // namespace

// ---- MainThreadExecutor -------------------------------------------------------

// The il2cpp object that owns a Rust executor. It lives as long as the container
// it is bound into, and is injectable like any other binding.
DECLARE_CLASS_CODEGEN_INTERFACES(LapizRs, MainThreadExecutor, System::Object, ::Zenject::ITickable*,
                                 ::System::IDisposable*) {
public:
    DECLARE_DEFAULT_CTOR();
    DECLARE_SIMPLE_DTOR();
    DECLARE_OVERRIDE_METHOD_MATCH(void, Tick, &::Zenject::ITickable::Tick);
    DECLARE_OVERRIDE_METHOD_MATCH(void, Dispose, &::System::IDisposable::Dispose);

public:  // The macros above end in a private section.
    std::shared_ptr<Owned<LapizExecutor>> executor;
};

void LapizRs::MainThreadExecutor::Tick() { executor->cb.tick(executor->cb.user_data); }
void LapizRs::MainThreadExecutor::Dispose() { executor->cb.close(executor->cb.user_data); }

// DEFINE_TYPE, but with a different class name in each mod. Every mod links its
// own copy of this shim, and custom-types looks classes up by name across the
// whole process, so a fixed name would find whichever mod registered first.
namespace {
using ExecutorRegistration = LapizRs::MainThreadExecutor::___TypeRegistration;

struct UniqueExecutorRegistration : ExecutorRegistration {
    char const* name() const override {
        // This object's address differs between loaded libraries.
        static std::string const unique =
            "MainThreadExecutor_" + std::to_string(reinterpret_cast<uintptr_t>(this));
        return unique.c_str();
    }
};
}  // namespace

custom_types::TypeRegistration* ExecutorRegistration::instance;
char* ExecutorRegistration::st_fields;
Il2CppClass* ExecutorRegistration::klass_ptr;
bool ExecutorRegistration::init = false;
size_t ExecutorRegistration::size() const { return sizeof(LapizRs::MainThreadExecutor); }
static UniqueExecutorRegistration executor_registration;

// ---- player loop --------------------------------------------------------------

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
// `loop`, unless this mod has one there already.
void insert_after(PlayerLoopSystem& loop, Il2CppClass const* anchor, void (*step)()) {
    // Profilers show the type. It is also how this mod finds its own steps.
    auto* own_type = ExecutorRegistration::klass_ptr;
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
}  // namespace

// ---- coroutines ---------------------------------------------------------------

namespace {
// Each step polls the Rust future once. Destroying the frame drops it.
custom_types::Helpers::Coroutine run_future(std::shared_ptr<Owned<LapizEnumerator>> owned) {
    Il2CppObject* current = nullptr;
    while (owned->cb.move_next(owned->cb.user_data, &current)) {
        // custom-types passes yielded values on as plain objects, so `current`
        // need not be an IEnumerator.
        co_yield as<System::Collections::IEnumerator>(current);
    }
}
}  // namespace

extern "C" {

const char* lapiz_last_error(void) { return has_error ? last_error.c_str() : nullptr; }

// ---- Zenjector ----------------------------------------------------------------

LapizZenjector* lapiz_zenjector_get(const char* mod_id, size_t mod_id_len, const char* version,
                                    size_t version_len, uint64_t version_long) {
    return guarded<LapizZenjector*>(nullptr, [&] {
        modloader::ModInfo info(view(mod_id, mod_id_len), view(version, version_len),
                                static_cast<size_t>(version_long));
        return reinterpret_cast<LapizZenjector*>(Zenjector::Get(info));
    });
}

bool lapiz_zenjector_install(LapizZenjector* zenjector, LapizLocation loc, LapizInstallCallback callback) {
    return guarded(false, [&] {
        auto fn = install_fn(callback);
        if (!require(zenjector, "zenjector")) return false;
        reinterpret_cast<Zenjector*>(zenjector)->Install(location(loc), std::move(fn));
        return true;
    });
}

bool lapiz_zenjector_install_with(LapizZenjector* zenjector, Il2CppClass* base_installer,
                                  LapizInstallCallback callback) {
    return guarded(false, [&] {
        auto fn = install_fn(callback);
        if (!require(zenjector, "zenjector") || !require(base_installer, "base_installer")) return false;
        Access::install(reinterpret_cast<Zenjector*>(zenjector), base_installer, std::move(fn));
        return true;
    });
}

bool lapiz_zenjector_install_installer(LapizZenjector* zenjector, Il2CppClass* installer, LapizLocation loc,
                                       Il2CppArray* parameters) {
    return guarded(false, [&] {
        if (!require(zenjector, "zenjector") || !require(installer, "installer")) return false;
        Access::install_installer(reinterpret_cast<Zenjector*>(zenjector), installer, location(loc),
                                  params(parameters));
        return true;
    });
}

bool lapiz_zenjector_install_installer_with(LapizZenjector* zenjector, Il2CppClass* installer,
                                            Il2CppClass* base_installer, Il2CppArray* parameters) {
    return guarded(false, [&] {
        if (!require(zenjector, "zenjector") || !require(installer, "installer") ||
            !require(base_installer, "base_installer"))
            return false;
        Access::install_installer(reinterpret_cast<Zenjector*>(zenjector), installer, base_installer,
                                  params(parameters));
        return true;
    });
}

bool lapiz_zenjector_mutate(LapizZenjector* zenjector, Il2CppClass* type, const char* contract,
                            size_t contract_len, LapizMutateCallback callback) {
    return guarded(false, [&] {
        auto owned = own(callback);
        if (!require(zenjector, "zenjector") || !require(type, "type")) return false;
        reinterpret_cast<Zenjector*>(zenjector)->Mutate(
            type, std::string(view(contract, contract_len)),
            [owned = std::move(owned)](::Zenject::SceneDecoratorContext* ctx, System::Object* obj) {
                owned->cb.invoke(owned->cb.user_data, reinterpret_cast<LapizSceneDecoratorContext*>(ctx),
                                 reinterpret_cast<Il2CppObject*>(obj));
            });
        return true;
    });
}

bool lapiz_zenjector_expose(LapizZenjector* zenjector, Il2CppClass* type, const char* contract,
                            size_t contract_len) {
    return guarded(false, [&] {
        if (!require(zenjector, "zenjector") || !require(type, "type")) return false;
        reinterpret_cast<Zenjector*>(zenjector)->Expose(type, std::string(view(contract, contract_len)));
        return true;
    });
}

// ---- ZenjectExtensions -----------------------------------------------------------

LapizScopeConcreteIdArgConditionCopyNonLazyBinder* lapiz_from_new_component_as_view_controller(
    LapizFromBinder* binder, LapizInstantiatedCallback on_instantiated) {
    using Result = LapizScopeConcreteIdArgConditionCopyNonLazyBinder*;
    return guarded<Result>(nullptr, [&]() -> Result {
        std::function<void(::Zenject::InjectContext*, System::Object*)> fn = nullptr;
        if (on_instantiated.invoke) {
            fn = [owned = own(on_instantiated)](::Zenject::InjectContext* ctx, System::Object* obj) {
                owned->cb.invoke(owned->cb.user_data, reinterpret_cast<LapizInjectContext*>(ctx),
                                 reinterpret_cast<Il2CppObject*>(obj));
            };
        } else if (on_instantiated.drop) {
            on_instantiated.drop(on_instantiated.user_data);
        }
        if (!require(binder, "binder")) return nullptr;
        return reinterpret_cast<Result>(Lapiz::Zenject::ZenjectExtensions::FromNewComponentAsViewController(
            as<::Zenject::FromBinder>(binder), std::move(fn)));
    });
}

LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder* lapiz_from_new_component_on_new_game_object(
    LapizFromBinder* binder, LapizGameObjectCreationParameters* game_object_info) {
    using Result = LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder*;
    return guarded<Result>(nullptr, [&]() -> Result {
        if (!require(binder, "binder")) return nullptr;
        auto info = game_object_info ? as<::Zenject::GameObjectCreationParameters>(game_object_info)
                                     : ::Zenject::GameObjectCreationParameters::New_ctor();
        return reinterpret_cast<Result>(Lapiz::Zenject::ZenjectExtensions::FromNewComponentOnNewGameObject(
            as<::Zenject::FromBinder>(binder), info));
    });
}

// ---- ObjectStateContainer ----------------------------------------------------------

LapizObjectStateContainer* lapiz_object_state_container_new(LapizTransform* main_parent) {
    return guarded<LapizObjectStateContainer*>(nullptr, [&] {
        return reinterpret_cast<LapizObjectStateContainer*>(
            new Lapiz::Objects::ObjectStateContainer(as<UnityEngine::Transform>(main_parent)));
    });
}

bool lapiz_object_state_container_revert(LapizObjectStateContainer* container) {
    return guarded(false, [&] {
        if (!require(container, "container")) return false;
        reinterpret_cast<Lapiz::Objects::ObjectStateContainer*>(container)->Revert();
        return true;
    });
}

void lapiz_object_state_container_free(LapizObjectStateContainer* container) {
    delete reinterpret_cast<Lapiz::Objects::ObjectStateContainer*>(container);
}

// ---- redecoration ------------------------------------------------------------------

LapizRedecoratorRegistration* lapiz_redecorator_registration_new(const char* contract, size_t contract_len,
                                                                 Il2CppReflectionType* prefab_type,
                                                                 Il2CppReflectionType* container_type,
                                                                 int32_t priority, bool chain,
                                                                 LapizRedecorateCallback callback) {
    return guarded<LapizRedecoratorRegistration*>(nullptr, [&]() -> LapizRedecoratorRegistration* {
        auto owned = own(callback);
        if (!require(prefab_type, "prefab_type") || !require(container_type, "container_type") ||
            !require(callback.invoke, "callback.invoke"))
            return nullptr;
        auto reg = TemplateRedecoratorRegistration::New_ctor(
            StringW(view(contract, contract_len)), as<System::Type>(prefab_type),
            as<System::Type>(container_type), static_cast<int>(priority), chain);
        Access::set_redecorate_call(reg, [owned = std::move(owned)](System::Object* value) {
            return as<System::Object>(
                owned->cb.invoke(owned->cb.user_data, reinterpret_cast<Il2CppObject*>(value)));
        });
        return reinterpret_cast<LapizRedecoratorRegistration*>(reg);
    });
}

bool lapiz_redecorator_registration_bind(LapizRedecoratorRegistration* registration, LapizDiContainer* container) {
    return guarded(false, [&] {
        if (!require(registration, "registration") || !require(container, "container")) return false;
        auto di = as<::Zenject::DiContainer>(container);
        auto ancestors = di->get_AncestorContainers();
        if (!ancestors || ancestors.size() == 0) {
            set_error("container has no ancestor container");
            return false;
        }
        bind_instance<Lapiz::Objects::RedecoratorRegistration*>(
            ancestors[0], as<Lapiz::Objects::RedecoratorRegistration>(registration));
        return true;
    });
}

// ---- SaberModelRegistration ----------------------------------------------------------

LapizSaberModelRegistrationWrapper* lapiz_saber_model_registration_from_type(const Il2CppClass* left_type,
                                                                             const Il2CppClass* right_type,
                                                                             int32_t priority) {
    using Lapiz::Sabers::SaberModelRegistration;
    return guarded<LapizSaberModelRegistrationWrapper*>(nullptr, [&] {
        auto reg = right_type ? std::make_shared<SaberModelRegistration>(left_type, right_type, priority)
                              : std::make_shared<SaberModelRegistration>(left_type, priority);
        return wrap(std::move(reg));
    });
}

LapizSaberModelRegistrationWrapper* lapiz_saber_model_registration_from_prefab(LapizSaberModelController* left_prefab,
                                                                               LapizSaberModelController* right_prefab,
                                                                               int32_t priority) {
    using Lapiz::Sabers::SaberModelRegistration;
    using GlobalNamespace::SaberModelController;
    return guarded<LapizSaberModelRegistrationWrapper*>(nullptr, [&] {
        auto left = as<SaberModelController>(left_prefab);
        auto reg = right_prefab ? std::make_shared<SaberModelRegistration>(
                                      left, as<SaberModelController>(right_prefab), priority)
                                : std::make_shared<SaberModelRegistration>(left, priority);
        return wrap(std::move(reg));
    });
}

LapizSaberModelRegistrationWrapper* lapiz_saber_model_registration_from_factory(LapizSaberModelFactory left,
                                                                                LapizSaberModelFactory right,
                                                                                int32_t priority) {
    using Lapiz::Sabers::SaberModelRegistration;
    return guarded<LapizSaberModelRegistrationWrapper*>(nullptr, [&]() -> LapizSaberModelRegistrationWrapper* {
        // Take ownership of both callbacks first so they drop on every path.
        SaberFactoryFn left_fn = left.invoke ? saber_factory_fn(left) : nullptr;
        SaberFactoryFn right_fn = right.invoke ? saber_factory_fn(right) : nullptr;
        if (!left.invoke && left.drop) left.drop(left.user_data);
        if (!right.invoke && right.drop) right.drop(right.user_data);
        if (!left_fn) {
            set_error("left.invoke is null");
            return nullptr;
        }
        auto reg = right_fn ? std::make_shared<SaberModelRegistration>(std::move(left_fn), std::move(right_fn), priority)
                            : std::make_shared<SaberModelRegistration>(std::move(left_fn), priority);
        return wrap(std::move(reg));
    });
}

bool lapiz_saber_model_registration_bind(LapizSaberModelRegistrationWrapper* registration,
                                         LapizDiContainer* container) {
    return guarded(false, [&] {
        if (!require(registration, "registration") || !require(container, "container")) return false;
        bind_instance<Lapiz::Sabers::SaberModelRegistrationWrapper*>(
            as<::Zenject::DiContainer>(container),
            as<Lapiz::Sabers::SaberModelRegistrationWrapper>(registration));
        return true;
    });
}

// ---- Affinity ---------------------------------------------------------------------------
//
// Lapiz's AffinityHookBuilder<T>::install needs a compile-time hook struct T, but
// only reads name/addr/hook/trampoline from it. This repeats its body with those
// values supplied at runtime.

LapizHookHandle* lapiz_affinity_hook_install(const LapizAffinityHook* hook, LapizDiContainer* container) {
    using Lapiz::Affinity::AffinityHookInfo;
    using Lapiz::Affinity::AffinityInjectedParameter;
    using Lapiz::Affinity::HookHandle;

    return guarded<LapizHookHandle*>(nullptr, [&]() -> LapizHookHandle* {
        if (!require(hook, "hook") || !require(container, "container") || !require(hook->hook, "hook->hook") ||
            !require(hook->trampoline, "hook->trampoline"))
            return nullptr;

        std::string name(view(hook->name.data, hook->name.len));
        if (name.empty()) {
            set_error("hook->name is empty");
            return nullptr;
        }

        // AffinityHookBuilder::install aborts the game here; report an error instead.
        void* addr = hook->target;
        if (!addr && hook->method) addr = reinterpret_cast<void*>(hook->method->methodPointer);
        if (!addr) {
            set_error("hook '" + name + "' has no target address (method not found or not compiled?)");
            return nullptr;
        }
        if (!hook->injected_class != !hook->injected) {
            set_error("hook->injected_class and hook->injected must be set together");
            return nullptr;
        }

        modloader::ModInfo mod(view(hook->mod_id.data, hook->mod_id.len),
                               view(hook->mod_version.data, hook->mod_version.len),
                               static_cast<size_t>(hook->mod_version_long));
        if (mod.id.empty()) {
            set_error("hook->mod_id is empty");
            return nullptr;
        }

        flamingo::HookPriority priority{};
        for (size_t i = 0; i < hook->before_len; i++)
            priority.befores.emplace_back(std::string(view(hook->before[i].data, hook->before[i].len)));
        for (size_t i = 0; i < hook->after_len; i++)
            priority.afters.emplace_back(std::string(view(hook->after[i].data, hook->after[i].len)));
        priority.is_final = hook->is_final;

        flamingo::HookInfo flamingo_info(hook->hook, addr, hook->trampoline,
                                         flamingo::HookNameMetadata{.name = name, .namespaze = mod.id},
                                         std::move(priority));

        std::optional<AffinityInjectedParameter> injected = std::nullopt;
        if (hook->injected) {
            auto slot = reinterpret_cast<safe_ptr<Il2CppObject*>*>(hook->injected);
            slot->emplace(nullptr);
            injected = AffinityInjectedParameter{
                .type = &hook->injected_class->byval_arg,
                .value = slot,
            };
        }

        auto info = AffinityHookInfo{
            .logger_ = Paper::LoggerContext(mod.id),
            .mod_ = mod,
            .hook_info_ = std::move(flamingo_info),
            .injected_parameter_ = injected,
        };

        auto di = as<::Zenject::DiContainer>(container);
        auto* handle = HookHandle::New_ctor();
        handle->Configure(mod, name, std::move(info));
        handle->container = di;

        auto id = static_cast<System::String*>(StringW(mod.id + ":" + name));
        di->BindInstance(handle)->WithId(static_cast<System::Object*>(id))->AsCached();
        di->BindInterfacesTo<HookHandle*>()->FromInstance(handle)->AsCached()->NonLazy();
        return reinterpret_cast<LapizHookHandle*>(handle);
    });
}

bool lapiz_hook_handle_is_installed(const LapizHookHandle* handle) {
    return handle && reinterpret_cast<const Lapiz::Affinity::HookHandle*>(handle)->IsInstalled();
}

bool lapiz_hook_handle_uninstall(LapizHookHandle* handle) {
    return guarded(false, [&] {
        if (!require(handle, "handle")) return false;
        return reinterpret_cast<Lapiz::Affinity::HookHandle*>(handle)->Uninstall();
    });
}

LapizInjectedSlot* lapiz_injected_slot_new(void) {
    return reinterpret_cast<LapizInjectedSlot*>(new safe_ptr<Il2CppObject*>());
}

Il2CppObject* lapiz_injected_slot_get(const LapizInjectedSlot* slot) {
    if (!slot) return nullptr;
    return reinterpret_cast<const safe_ptr<Il2CppObject*>*>(slot)->unchecked_ptr();
}

// ---- async ------------------------------------------------------------------

bool lapiz_executor_install(LapizDiContainer* container, LapizExecutor executor) {
    return guarded(false, [&] {
        auto owned = own(executor);
        if (!require(container, "container")) return false;
        register_custom_types();
        auto* object = LapizRs::MainThreadExecutor::New_ctor();
        object->executor = std::move(owned);
        as<::Zenject::DiContainer>(container)
            ->BindInterfacesAndSelfTo<LapizRs::MainThreadExecutor*>()
            ->FromInstance(object)
            ->AsCached()
            ->NonLazy();
        return true;
    });
}

bool lapiz_player_loop_install(void (*fixed_update)(void), void (*end_of_frame)(void)) {
    return guarded(false, [&] {
        namespace Phases = UnityEngine::PlayerLoop;
        register_custom_types();
        GcPause pause;
        // A copy, so nothing changes until SetPlayerLoop.
        auto loop = UnityEngine::LowLevel::PlayerLoop::GetCurrentPlayerLoop();
        if (!loop.subSystemList) throw std::runtime_error("the player loop is empty");
        insert_after(loop, i2c::class_of<Phases::FixedUpdate_ScriptRunDelayedFixedFrameRate>(), fixed_update);
        insert_after(loop, i2c::class_of<Phases::PostLateUpdate_PlayerSendFrameComplete>(), end_of_frame);
        UnityEngine::LowLevel::PlayerLoop::SetPlayerLoop(loop);
        return true;
    });
}

LapizMainThreadExecutor* lapiz_executor_resolve(LapizDiContainer* container) {
    return guarded<LapizMainThreadExecutor*>(nullptr, [&]() -> LapizMainThreadExecutor* {
        if (!require(container, "container")) return nullptr;
        register_custom_types();
        auto* zenject = as<::Zenject::DiContainer>(container);
        if (!zenject->HasBinding<LapizRs::MainThreadExecutor*>()) return nullptr;
        return as<LapizMainThreadExecutor>(zenject->Resolve<LapizRs::MainThreadExecutor*>());
    });
}

const Il2CppClass* lapiz_executor_class(void) {
    return guarded<const Il2CppClass*>(nullptr, [] {
        register_custom_types();
        return ExecutorRegistration::klass_ptr;
    });
}

const LapizTaskQueue* lapiz_executor_queue(const LapizMainThreadExecutor* executor) {
    return as<LapizRs::MainThreadExecutor const>(executor)->executor->cb.user_data;
}

bool lapiz_task_on_completed(LapizTask* task, LapizTaskContinuation continuation) {
    return guarded(false, [&] {
        std::function<void()> resume = [owned = own(continuation)] { owned->cb.invoke(owned->cb.user_data); };
        if (!require(task, "task")) return false;
        register_custom_types();
        // What `await task.ConfigureAwait(false)` does: resume on any thread,
        // without capturing the caller's context.
        System::Runtime::CompilerServices::TaskAwaiter::OnCompletedInternal(
            as<System::Threading::Tasks::Task>(task),
            custom_types::MakeDelegate<System::Action*>(resume),
            /*continueOnCapturedContext=*/false,
            /*flowExecutionContext=*/false);
        return true;
    });
}

LapizIEnumerator* lapiz_enumerator_new(LapizEnumerator enumerator) {
    return guarded<LapizIEnumerator*>(nullptr, [&] {
        auto coroutine = custom_types::Helpers::CoroutineHelper::New(run_future(own(enumerator)));
        return as<LapizIEnumerator>(static_cast<System::Collections::IEnumerator*>(coroutine));
    });
}

}  // extern "C"
