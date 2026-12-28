// Implements lapiz_c.h on top of Lapiz's C++ API. build.rs compiles this file
// with the NDK against the headers that `qpm2 restore` puts in extern/includes,
// and links the result against liblapiz.so.

#include "lapiz_c.h"

#include <exception>
#include <memory>
#include <string>
#include <string_view>
#include <utility>

#include "lapiz/affinity/affinity.hpp"
#include "lapiz/AttributeRegistration.hpp"
#include "lapiz/objects/ObjectStateContainer.hpp"
#include "lapiz/objects/RedecoratorRegistration.hpp"
#include "lapiz/objects/TemplateRedecoratorRegistration.hpp"
#include "lapiz/sabers/SaberModelRegistration.hpp"
#include "lapiz/utilities/ZenjectExtensions.hpp"
#include "lapiz/zenject/Location.hpp"
#include "lapiz/zenject/Zenjector.hpp"

#include "Zenject/ConcreteIdBinderGeneric_1.hpp"
#include "Zenject/DiContainer.hpp"
#include "Zenject/FromBinderGeneric_1.hpp"
#include "Zenject/ScopeConcreteIdArgConditionCopyNonLazyBinder.hpp"
#include "System/Type.hpp"

namespace {

using Lapiz::Zenject::Zenjector;
using Lapiz::Zenject::ZenjectorCallback;
using Lapiz::Objects::TemplateRedecoratorRegistration;

// ---- access to private members ---------------------------------------------
//
// Zenjector's Il2CppClass* overloads of Install are private (the public API
// reaches them through templates that need a compile-time C++ type), but
// liblapiz.so exports them. An explicit template instantiation may name a
// private member ([temp.spec.general]/6), which is how we take its address
// without editing Lapiz's headers.

template <typename Tag, typename Tag::type Member>
struct Steal {
    friend typename Tag::type get(Tag) { return Member; }
};

struct InstallWithBase {
    using type = void (Zenjector::*)(Il2CppClass*, ZenjectorCallback);
    friend type get(InstallWithBase);
};
template struct Steal<InstallWithBase, &Zenjector::Install>;

struct InstallInstallerWithBase {
    using type = void (Zenjector::*)(Il2CppClass*, Il2CppClass*, ArrayW<System::Object*>);
    friend type get(InstallInstallerWithBase);
};
template struct Steal<InstallInstallerWithBase, &Zenjector::Install>;

struct InstallInstallerAtLocation {
    using type = void (Zenjector::*)(Il2CppClass*, Lapiz::Zenject::Location, ArrayW<System::Object*>);
    friend type get(InstallInstallerAtLocation);
};
template struct Steal<InstallInstallerAtLocation, &Zenjector::Install>;

struct RedecorateCall {
    using type = std::function<System::Object*(System::Object*)> TemplateRedecoratorRegistration::*;
    friend type get(RedecorateCall);
};
template struct Steal<RedecorateCall, &TemplateRedecoratorRegistration::_redecorateCall>;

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

template <typename T>
T* as(void* p) {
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
        (reinterpret_cast<Zenjector*>(zenjector)->*get(InstallWithBase{}))(base_installer, std::move(fn));
        return true;
    });
}

bool lapiz_zenjector_install_installer(LapizZenjector* zenjector, Il2CppClass* installer, LapizLocation loc,
                                       Il2CppArray* parameters) {
    return guarded(false, [&] {
        if (!require(zenjector, "zenjector") || !require(installer, "installer")) return false;
        (reinterpret_cast<Zenjector*>(zenjector)->*get(InstallInstallerAtLocation{}))(installer, location(loc),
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
        (reinterpret_cast<Zenjector*>(zenjector)->*get(InstallInstallerWithBase{}))(installer, base_installer,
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
        reg->*get(RedecorateCall{}) = [owned = std::move(owned)](System::Object* value) {
            return as<System::Object>(
                owned->cb.invoke(owned->cb.user_data, reinterpret_cast<Il2CppObject*>(value)));
        };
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

}  // extern "C"
