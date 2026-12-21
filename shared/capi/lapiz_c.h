/*
 * Lapiz's C API, for languages that can't call its C++ API (std::function,
 * std::string, cordl types). Implemented in src/capi/lapiz_c.cpp and exported
 * from liblapiz.so. The Rust bindings in rust/ are generated from this file.
 *
 * Treat it as a stable ABI: add functions rather than changing existing ones.
 *
 * Conventions:
 *  - Every il2cpp / Unity / Zenject object is an opaque pointer.
 *  - Callbacks are passed as {invoke, user_data, drop}. Lapiz may copy and keep
 *    the callback for the life of the process; `drop(user_data)` runs once when
 *    the last copy is destroyed. `drop` may be NULL.
 *  - Functions that can fail return `false` / NULL and record a message that
 *    `lapiz_last_error()` returns on the same thread. C++ exceptions never
 *    cross this boundary.
 */
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "../_config.h"

#ifdef __cplusplus
extern "C" {
#endif

/* ---- opaque il2cpp handles ---------------------------------------------- */

typedef struct Il2CppClass Il2CppClass;
typedef struct Il2CppObject Il2CppObject;
typedef struct Il2CppArray Il2CppArray;
typedef struct Il2CppReflectionType Il2CppReflectionType; /* System.Type */
typedef struct MethodInfo MethodInfo;

/* ---- opaque game / Zenject handles -------------------------------------- */

typedef struct LapizZenjector LapizZenjector;
typedef struct LapizDiContainer LapizDiContainer;                     /* Zenject.DiContainer */
typedef struct LapizSceneDecoratorContext LapizSceneDecoratorContext; /* Zenject.SceneDecoratorContext */
typedef struct LapizInjectContext LapizInjectContext;                 /* Zenject.InjectContext */
typedef struct LapizFromBinder LapizFromBinder;                       /* Zenject.FromBinder */
typedef struct LapizScopeConcreteIdArgConditionCopyNonLazyBinder LapizScopeConcreteIdArgConditionCopyNonLazyBinder;
typedef struct LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder;
typedef struct LapizGameObjectCreationParameters LapizGameObjectCreationParameters;
typedef struct LapizTransform LapizTransform;                             /* UnityEngine.Transform */
typedef struct LapizSaberModelController LapizSaberModelController;       /* SaberModelController */
typedef struct LapizSaberModelRegistrationWrapper LapizSaberModelRegistrationWrapper;
typedef struct LapizRedecoratorRegistration LapizRedecoratorRegistration; /* Lapiz.Objects.TemplateRedecoratorRegistration */
typedef struct LapizObjectStateContainer LapizObjectStateContainer;       /* native, owned by the caller */
typedef struct LapizHookHandle LapizHookHandle;                           /* Lapiz.Affinity.HookHandle */
typedef struct LapizInjectedSlot LapizInjectedSlot;                       /* native safe_ptr<Il2CppObject*> */

/* ---- Lapiz::Zenject::Location (bit flags) ------------------------------- */

typedef int32_t LapizLocation;

#define LAPIZ_LOCATION_NONE 0
#define LAPIZ_LOCATION_APP 1
#define LAPIZ_LOCATION_MENU 2
#define LAPIZ_LOCATION_STANDARD_PLAYER 4
#define LAPIZ_LOCATION_CAMPAIGN_PLAYER 8
#define LAPIZ_LOCATION_MULTI 16
#define LAPIZ_LOCATION_TUTORIAL 32
#define LAPIZ_LOCATION_GAME_CORE 64
#define LAPIZ_LOCATION_MULTIPLAYER_CORE 128
#define LAPIZ_LOCATION_CONNECTED_PLAYER 256
#define LAPIZ_LOCATION_ALWAYS_MULTI_PLAYER 512
#define LAPIZ_LOCATION_INACTIVE_MULTI_PLAYER 1024

/* ---- callbacks ---------------------------------------------------------- */

typedef void (*LapizDropFn)(void* user_data);

typedef struct LapizInstallCallback {
    void (*invoke)(void* user_data, LapizDiContainer* container);
    void* user_data;
    LapizDropFn drop;
} LapizInstallCallback;

typedef struct LapizMutateCallback {
    void (*invoke)(void* user_data, LapizSceneDecoratorContext* context, Il2CppObject* instance);
    void* user_data;
    LapizDropFn drop;
} LapizMutateCallback;

typedef struct LapizInstantiatedCallback {
    void (*invoke)(void* user_data, LapizInjectContext* context, Il2CppObject* instance);
    void* user_data;
    LapizDropFn drop;
} LapizInstantiatedCallback;

typedef struct LapizSaberModelFactory {
    LapizSaberModelController* (*invoke)(void* user_data);
    void* user_data;
    LapizDropFn drop;
} LapizSaberModelFactory;

typedef struct LapizRedecorateCallback {
    Il2CppObject* (*invoke)(void* user_data, Il2CppObject* prefab);
    void* user_data;
    LapizDropFn drop;
} LapizRedecorateCallback;

/* Invoked at most once. `drop` runs whether or not it was invoked. */
typedef struct LapizOnceCallback {
    void (*invoke)(void* user_data);
    void* user_data;
    LapizDropFn drop;
} LapizOnceCallback;

/* A Rust executor, owned by the il2cpp object it is installed as. */
typedef struct LapizExecutor {
    void (*tick)(void* user_data);  /* once per frame, on the main thread */
    void (*close)(void* user_data); /* the container was disposed */
    void* user_data;
    LapizDropFn drop;               /* the il2cpp object was collected */
} LapizExecutor;

/* ---- errors ------------------------------------------------------------- */

/* Message for the last failed call on this thread, or NULL. Valid until the
 * next lapiz_* call on this thread. */
LAPIZ_EXPORT const char* lapiz_last_error(void);

/* ---- Lapiz::Attributes (exported directly by liblapiz.so) --------------- */

/* Registers every pending Lapiz attribute registration. */
LAPIZ_EXPORT void AutoRegister(void);

/* ---- Lapiz::Zenject::Zenjector ------------------------------------------ */

/* Returns the zenjector for a mod, creating it on first use. Strings are
 * copied. Never returns NULL on success. */
LAPIZ_EXPORT LapizZenjector* lapiz_zenjector_get(const char* mod_id, size_t mod_id_len,
                                    const char* version, size_t version_len,
                                    uint64_t version_long);

/* Runs `callback` with the container of every installer at `location`. */
LAPIZ_EXPORT bool lapiz_zenjector_install(LapizZenjector* zenjector, LapizLocation location,
                             LapizInstallCallback callback);

/* Runs `callback` with the container whenever `base_installer` installs. */
LAPIZ_EXPORT bool lapiz_zenjector_install_with(LapizZenjector* zenjector, Il2CppClass* base_installer,
                                  LapizInstallCallback callback);

/* Installs the custom installer type `installer` at `location`. `parameters`
 * (an object[] or NULL) replaces Zenject constructor injection. */
LAPIZ_EXPORT bool lapiz_zenjector_install_installer(LapizZenjector* zenjector, Il2CppClass* installer,
                                       LapizLocation location, Il2CppArray* parameters);

/* Installs the custom installer type `installer` alongside `base_installer`. */
LAPIZ_EXPORT bool lapiz_zenjector_install_installer_with(LapizZenjector* zenjector, Il2CppClass* installer,
                                            Il2CppClass* base_installer, Il2CppArray* parameters);

/* Finds the first instance of `type` in the decorator context named
 * `contract` and passes it to `callback`. */
LAPIZ_EXPORT bool lapiz_zenjector_mutate(LapizZenjector* zenjector, Il2CppClass* type,
                            const char* contract, size_t contract_len,
                            LapizMutateCallback callback);

/* Finds the first instance of `type` in the decorator context named
 * `contract` and binds it into the active container. */
LAPIZ_EXPORT bool lapiz_zenjector_expose(LapizZenjector* zenjector, Il2CppClass* type,
                            const char* contract, size_t contract_len);

/* ---- Lapiz::Zenject::ZenjectExtensions ---------------------------------- */

/* `on_instantiated.invoke` may be NULL. */
LAPIZ_EXPORT LapizScopeConcreteIdArgConditionCopyNonLazyBinder*
lapiz_from_new_component_as_view_controller(LapizFromBinder* binder,
                                            LapizInstantiatedCallback on_instantiated);

LAPIZ_EXPORT LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder*
lapiz_from_new_component_on_new_game_object(LapizFromBinder* binder,
                                            LapizGameObjectCreationParameters* game_object_info);

/* ---- Lapiz::Objects::ObjectStateContainer ------------------------------- */

/* Snapshots the active state, pose, scale and parent of `main_parent` and its
 * children. Free the result with lapiz_object_state_container_free. */
LAPIZ_EXPORT LapizObjectStateContainer* lapiz_object_state_container_new(LapizTransform* main_parent);
LAPIZ_EXPORT bool lapiz_object_state_container_revert(LapizObjectStateContainer* container);
LAPIZ_EXPORT void lapiz_object_state_container_free(LapizObjectStateContainer* container);

/* ---- Lapiz::Objects redecoration ---------------------------------------- */

/* Creates a TemplateRedecoratorRegistration that rewrites the prefab stored in
 * field `contract` of `container_type` (a System.Type) before Zenject
 * instantiates it. Bind the result with lapiz_redecorator_registration_bind. */
LAPIZ_EXPORT LapizRedecoratorRegistration* lapiz_redecorator_registration_new(
    const char* contract, size_t contract_len,
    Il2CppReflectionType* prefab_type, Il2CppReflectionType* container_type,
    int32_t priority, bool chain, LapizRedecorateCallback callback);

/* Binds `registration` into the first ancestor of `container`, as
 * Lapiz::Objects::Registration::RegisterRedecorator does. */
LAPIZ_EXPORT bool lapiz_redecorator_registration_bind(LapizRedecoratorRegistration* registration,
                                         LapizDiContainer* container);

/* ---- Lapiz::Sabers::SaberModelRegistration ------------------------------ */

/* Each constructor returns a SaberModelRegistrationWrapper, an il2cpp object
 * to bind into the player container with
 * lapiz_saber_model_registration_bind. Pass NULL as `right_*` to use the left
 * value for both hands. */
LAPIZ_EXPORT LapizSaberModelRegistrationWrapper* lapiz_saber_model_registration_from_type(
    const Il2CppClass* left_type, const Il2CppClass* right_type, int32_t priority);

LAPIZ_EXPORT LapizSaberModelRegistrationWrapper* lapiz_saber_model_registration_from_prefab(
    LapizSaberModelController* left_prefab, LapizSaberModelController* right_prefab,
    int32_t priority);

/* Set `right.invoke` to NULL to use `left` for both hands. */
LAPIZ_EXPORT LapizSaberModelRegistrationWrapper* lapiz_saber_model_registration_from_factory(
    LapizSaberModelFactory left, LapizSaberModelFactory right, int32_t priority);

/* Binds `registration` into `container` so Lapiz's SaberModelProvider sees it. */
LAPIZ_EXPORT bool lapiz_saber_model_registration_bind(LapizSaberModelRegistrationWrapper* registration,
                                         LapizDiContainer* container);

/* ---- Lapiz::Affinity ---------------------------------------------------- */

typedef struct LapizStr {
    const char* data;
    size_t len;
} LapizStr;

/* The runtime equivalent of a MAKE_AFFINITY_HOOK struct plus the
 * AffinityHookBuilder settings. */
typedef struct LapizAffinityHook {
    LapizStr mod_id;          /* hook namespace; also the before/after key */
    LapizStr mod_version;
    uint64_t mod_version_long;
    LapizStr name;            /* unique within the mod */

    void* target;              /* address to hook; if NULL, `method` is used */
    const MethodInfo* method;  /* hooks method->methodPointer */
    void* hook;                /* the replacement function */
    void** trampoline;         /* flamingo writes the original function here */

    const LapizStr* before;    /* mod ids this hook runs before */
    size_t before_len;
    const LapizStr* after;     /* mod ids this hook runs after */
    size_t after_len;
    bool is_final;             /* run closest to the original function */

    /* Optional: resolve an instance of this class from the container when the
     * hook installs and store it in `injected`. Both or neither. */
    Il2CppClass* injected_class;
    LapizInjectedSlot* injected;
} LapizAffinityHook;

/* Binds a HookHandle for `hook` into `container`, as AffinityHookBuilder::install
 * does: by id "mod_id:name", and through its interfaces as NonLazy, so Zenject
 * installs the hook once the container is ready and uninstalls it on
 * disposal. Copies everything in `hook` except the trampoline and slot
 * pointers, which must stay valid for the life of the process.
 *
 * Note: if flamingo later refuses the hook (inside HookHandle::Initialize),
 * Lapiz aborts the game; that failure cannot be reported here. */
LAPIZ_EXPORT LapizHookHandle* lapiz_affinity_hook_install(const LapizAffinityHook* hook, LapizDiContainer* container);

LAPIZ_EXPORT bool lapiz_hook_handle_is_installed(const LapizHookHandle* handle);

/* Uninstalls the hook early. Returns false if it was not installed or flamingo
 * failed to remove it. */
LAPIZ_EXPORT bool lapiz_hook_handle_uninstall(LapizHookHandle* handle);

/* A GC-safe slot for an injected object. Never freed. */
LAPIZ_EXPORT LapizInjectedSlot* lapiz_injected_slot_new(void);

/* The injected object, or NULL while the hook is not installed. */
LAPIZ_EXPORT Il2CppObject* lapiz_injected_slot_get(const LapizInjectedSlot* slot);

/* ---- async -------------------------------------------------------------- */

/* Binds `executor` into `container` as a MainThreadExecutor, an il2cpp object
 * that Zenject ticks and disposes. Call from a Zenject install callback. */
LAPIZ_EXPORT bool lapiz_executor_install(LapizDiContainer* container, LapizExecutor executor);

/* The MainThreadExecutor bound in `container` or one of its parents. NULL with
 * no error set if there is none. */
LAPIZ_EXPORT Il2CppObject* lapiz_executor_resolve(LapizDiContainer* container);

/* The class of this mod's MainThreadExecutor, or NULL on error. */
LAPIZ_EXPORT const Il2CppClass* lapiz_executor_class(void);

/* The `user_data` that `executor`, a MainThreadExecutor, was installed with. */
LAPIZ_EXPORT void* lapiz_executor_user_data(Il2CppObject* executor);

/* Runs `callback` on the main thread through Lapiz's MainThreadScheduler:
 * immediately if already there, otherwise on its next tick. */
LAPIZ_EXPORT bool lapiz_async_schedule(LapizOnceCallback callback);

/* Invokes `callback` when `task`, a System.Threading.Tasks.Task, completes, on
 * whichever thread C# picks. Also works if it has already completed. */
LAPIZ_EXPORT bool lapiz_task_on_completed(Il2CppObject* task, LapizOnceCallback callback);

#ifdef __cplusplus
}
#endif
