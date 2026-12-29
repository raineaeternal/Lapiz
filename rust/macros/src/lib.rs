//! Proc macros for `lapiz_rs`. Use them through `lapiz_rs`: the generated
//! code refers to `::lapiz_rs`.

mod args;
mod hook;

use proc_macro::TokenStream;
use quote::quote;
use syn::{ItemFn, parse_macro_input};

/// Declares an affinity hook (Lapiz's `MAKE_AFFINITY_HOOK`).
///
/// ```ignore
/// #[affinity_hook(PauseController::Pause, after = "other-mod")]
/// #[inject(GameplayCoreSceneSetupData)]
/// fn log_pause(this: &mut PauseController) {
///     let setup = log_pause.injected();
///     log_pause.original(this)
/// }
///
/// log_pause.install(container)?;
/// ```
///
/// Target: a path like `PauseController::Pause`, such as one from `bs_cordl`,
/// or `"Namespace", "Class", "Method"` (`""` is the global namespace). Prefer the
/// path: its signature is checked at compile time.
///
/// Options, all `&str` expressions except `final`:
///
/// * `before = ...`, `after = ...`: mod ids to order against. Repeatable.
/// * `final`: run closest to the original method.
/// * `mod_id = ...`, `version = ...`: default to the package name and version.
///
/// # Checking the signature
///
/// With a path, it is a compile error to declare another number of parameters, or
/// a type that stands for a different C# type. This works like quest-hook-rs's
/// `#[hook]`. `Gc<T>`, `NonNullGc<T>`, `&mut T`, `Option<&mut T>` and `*mut T` are
/// the same C# type, and a `Result` counts as the type inside it. These only
/// apply to a path:
///
/// * `method = "Name"`: the C# name, if the Rust one differs. `bs_cordl` renames
///   overloads and constructors:
///   `#[affinity_hook(Foo::_ctor, method = ".ctor")]`.
/// * `#[untyped]` on a parameter: don't check its type.
/// * `untyped_return`: don't check the return type.
/// * `unchecked`: check nothing. The method does not have to exist in Rust.
///
/// `install` always looks for a method that the hook's types can be used for, and
/// fails if the game has none.
///
/// Write the C# signature, with `this` first for instance methods (or
/// mark the first parameter `#[this]`). The
/// trailing `MethodInfo*` is handled by the macro.
///
/// A C# exception, such as one thrown by the original method, passes through
/// the hook to its caller. This needs the `unwind` panic strategy, and must not
/// cross a `catch_unwind`, which aborts on it. A Rust panic that would leave
/// the hook aborts the game.
///
/// The function becomes a static with:
///
/// * `original(args...)`: calls the next hook. Panics if not installed.
/// * `injected()`: the `#[inject(T)]` object, null while not installed.
/// * `install(container)`: finds and checks the target, then binds the hook.
/// * `builder()`: like `install`, but returns the `HookBuilder`.
/// * `unsafe builder_for(target)`: a `HookBuilder` for any target, unchecked.
#[proc_macro_attribute]
pub fn affinity_hook(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(attr as args::HookArgs);
    let item = parse_macro_input!(item as ItemFn);
    hook::expand(args, item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Injects a `T` from the hook's container (Lapiz's
/// `MAKE_AFFINITY_HOOK_INJECTED`). Goes before or after `#[affinity_hook]`.
#[proc_macro_attribute]
pub fn inject(attr: TokenStream, item: TokenStream) -> TokenStream {
    let attr = proc_macro2::TokenStream::from(attr);
    let mut item = parse_macro_input!(item as ItemFn);
    // Written before #[affinity_hook]: swap them so affinity_hook expands
    // first and reads #[inject] as plain tokens.
    let Some(position) = item.attrs.iter().position(hook::is_affinity_hook) else {
        return syn::Error::new_spanned(
            &item.sig.ident,
            "`#[inject(...)]` only works on a function marked `#[affinity_hook(...)]`",
        )
        .into_compile_error()
        .into();
    };
    let hook_attr = item.attrs.remove(position);
    quote!(#hook_attr #[inject(#attr)] #item).into()
}
