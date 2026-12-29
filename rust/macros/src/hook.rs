use proc_macro2::TokenStream;
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned;
use syn::{
    Attribute, Error, Expr, FnArg, Ident, ItemFn, LitStr, Pat, PatType, Path, ReturnType, Token,
    Type,
};

/// What the hook replaces.
enum Target {
    /// `"Namespace", "Class", "Method"`
    Names {
        namespace: LitStr,
        class: LitStr,
        method: LitStr,
    },
    /// `Class::Method`, a method on a `libil2cpp::Type`
    Method {
        class: Path,
        method: Path,
        /// The C# name: the path's last segment, unless `method = ...` gives it.
        name: String,
    },
}

/// The arguments of `#[affinity_hook(...)]`.
pub struct HookArgs {
    target: Target,
    mod_id: Option<Expr>,
    version: Option<Expr>,
    before: Vec<Expr>,
    after: Vec<Expr>,
    is_final: bool,
    /// Don't check the signature at compile time.
    unchecked: bool,
    /// Don't check the return type at compile time.
    untyped_return: bool,
}

/// For options about the compile-time check, on a hook that has none.
fn needs_path(tokens: impl ToTokens) -> Error {
    Error::new_spanned(
        tokens,
        "this only applies to hooks that target a path, such as `Class::Method`",
    )
}

fn has_attr(arg: &PatType, name: &str) -> bool {
    arg.attrs.iter().any(|a| a.path().is_ident(name))
}

impl Parse for HookArgs {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let target = if input.peek(LitStr) {
            let namespace = input.parse()?;
            input.parse::<Token![,]>()?;
            let class = input.parse()?;
            input.parse::<Token![,]>()?;
            let method = input.parse()?;
            Target::Names {
                namespace,
                class,
                method,
            }
        } else {
            let method: Path = input.parse()?;
            let mut class = method.clone();
            let last = class.segments.pop().map(|pair| pair.into_value().ident);
            class.segments.pop_punct();
            match last {
                Some(name) if !class.segments.is_empty() => Target::Method {
                    class,
                    method,
                    name: name.unraw().to_string(),
                },
                _ => {
                    return Err(Error::new_spanned(
                        method,
                        "expected \"Namespace\", \"Class\", \"Method\" or a path such as `Class::Method`",
                    ));
                }
            }
        };

        let mut args = Self {
            target,
            mod_id: None,
            version: None,
            before: Vec::new(),
            after: Vec::new(),
            is_final: false,
            unchecked: false,
            untyped_return: false,
        };
        let mut renamed = false;

        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            if let Some(token) = input.parse::<Option<Token![final]>>()? {
                if args.is_final {
                    return Err(Error::new_spanned(token, "duplicate `final`"));
                }
                args.is_final = true;
                continue;
            }

            let key: Ident = input.parse()?;
            let is_path = matches!(args.target, Target::Method { .. });
            if key == "unchecked" || key == "untyped_return" {
                if !is_path {
                    return Err(needs_path(key));
                }
                if key == "unchecked" {
                    args.unchecked = true;
                } else {
                    args.untyped_return = true;
                }
                continue;
            }
            input.parse::<Token![=]>()?;
            if key == "method" {
                let value: LitStr = input.parse()?;
                let Target::Method { name, .. } = &mut args.target else {
                    return Err(needs_path(key));
                };
                if renamed {
                    return Err(Error::new_spanned(key, "duplicate argument"));
                }
                *name = value.value();
                renamed = true;
                continue;
            }
            let value: Expr = input.parse()?;
            let slot = match key.to_string().as_str() {
                "before" => {
                    args.before.push(value);
                    continue;
                }
                "after" => {
                    args.after.push(value);
                    continue;
                }
                "mod_id" => &mut args.mod_id,
                "version" => &mut args.version,
                other => {
                    return Err(Error::new_spanned(
                        &key,
                        format!(
                            "unknown argument `{other}`; expected `before`, `after`, `final`, `mod_id`, `version`, `method`, `unchecked` or `untyped_return`"
                        ),
                    ));
                }
            };
            if slot.is_some() {
                return Err(Error::new_spanned(key, "duplicate argument"));
            }
            *slot = Some(value);
        }

        Ok(args)
    }
}

/// Whether `attr` is `#[affinity_hook]`, under any path.
pub fn is_affinity_hook(attr: &Attribute) -> bool {
    attr.path()
        .segments
        .last()
        .is_some_and(|s| s.ident == "affinity_hook")
}

/// Removes `#[inject(T)]` from `attrs`, returning `T`.
fn take_inject(attrs: &mut Vec<Attribute>) -> syn::Result<Option<Type>> {
    let mut inject = None;
    let mut error: Option<Error> = None;
    attrs.retain(|attr| {
        if !attr.path().is_ident("inject") {
            return true;
        }
        let result = if inject.is_some() {
            Err(Error::new_spanned(attr, "duplicate `#[inject]`"))
        } else {
            attr.parse_args::<Type>().map(|ty| inject = Some(ty))
        };
        if let Err(e) = result {
            match &mut error {
                Some(error) => error.combine(e),
                None => error = Some(e),
            }
        }
        false
    });
    match error {
        Some(error) => Err(error),
        None => Ok(inject),
    }
}

fn validate(args: &HookArgs, item: &ItemFn) -> syn::Result<()> {
    let sig = &item.sig;
    if let Some(token) = &sig.constness {
        return Err(Error::new_spanned(
            token,
            "affinity hooks cannot be `const`",
        ));
    }
    if let Some(token) = &sig.asyncness {
        return Err(Error::new_spanned(
            token,
            "affinity hooks cannot be `async`",
        ));
    }
    if let Some(abi) = &sig.abi {
        return Err(Error::new_spanned(
            abi,
            "remove the ABI: the macro generates the `extern \"C-unwind\"` function",
        ));
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return Err(Error::new_spanned(
            &sig.generics,
            "affinity hooks cannot be generic",
        ));
    }
    if let Some(variadic) = &sig.variadic {
        return Err(Error::new_spanned(
            variadic,
            "affinity hooks cannot be variadic",
        ));
    }
    for (i, input) in sig.inputs.iter().enumerate() {
        match input {
            FnArg::Receiver(receiver) => {
                return Err(Error::new_spanned(
                    receiver,
                    "affinity hooks cannot take `self`; name the instance parameter `this`",
                ));
            }
            FnArg::Typed(arg) if i > 0 && is_this(arg) => {
                return Err(Error::new_spanned(
                    arg,
                    "`this` must be the first parameter",
                ));
            }
            FnArg::Typed(arg) if has_attr(arg, "untyped") && matches!(args.target, Target::Names { .. }) => {
                return Err(needs_path(arg));
            }
            FnArg::Typed(_) => {}
        }
    }
    Ok(())
}

fn is_this(arg: &PatType) -> bool {
    matches!(&*arg.pat, Pat::Ident(pat) if pat.ident == "this") || has_attr(arg, "this")
}

fn upper_camel(name: &str) -> String {
    name.trim_start_matches("r#")
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect()
}

pub fn expand(args: HookArgs, mut item: ItemFn) -> syn::Result<TokenStream> {
    let inject = take_inject(&mut item.attrs)?;
    validate(&args, &item)?;
    let method_check = method_check(&args, &item);
    // `#[this]` and `#[untyped]` are only for this macro.
    for input in &mut item.sig.inputs {
        if let FnArg::Typed(arg) = input {
            arg.attrs.retain(|a| !a.path().is_ident("this") && !a.path().is_ident("untyped"));
        }
    }

    let lapiz = quote!(::lapiz_rs);
    let il2cpp = quote!(::lapiz_rs::libil2cpp);
    let private = quote!(::lapiz_rs::affinity::__private);

    let name = &item.sig.ident;
    let name_str = name.to_string().trim_start_matches("r#").to_owned();
    let vis = &item.vis;
    let struct_name = format_ident!("{}Hook", upper_camel(&name_str));
    let hook_fn = format_ident!("__affinity_hook_{}", name_str);

    // Docs go on the static, cfg on everything, the rest on the body.
    let (docs, rest): (Vec<_>, Vec<_>) = item.attrs.iter().partition(|a| a.path().is_ident("doc"));
    let (cfgs, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|a| a.path().is_ident("cfg"));

    let mut inputs = item.sig.inputs.iter().map(|input| match input {
        FnArg::Typed(arg) => arg,
        FnArg::Receiver(_) => unreachable!("rejected by validate"),
    });
    let mut this = None;
    let mut params = Vec::new();
    if let Some(first) = inputs.next() {
        if is_this(first) {
            this = Some(&*first.ty);
        } else {
            params.push(&*first.ty);
        }
    }
    params.extend(inputs.map(|arg| &*arg.ty));

    let ret: Type = match &item.sig.output {
        ReturnType::Default => syn::parse_quote!(()),
        ReturnType::Type(_, ty) => (**ty).clone(),
    };

    let param_names: Vec<Ident> = (0..params.len()).map(|i| format_ident!("p{}", i)).collect();
    let this_actual = this.map(|ty| quote!(<#ty as #il2cpp::ThisParameter>::Actual));
    let param_actuals: Vec<_> = params
        .iter()
        .map(|ty| quote!(<#ty as #il2cpp::Parameter>::Actual))
        .collect();
    let ret_actual = quote!(<#ret as #il2cpp::Return>::Actual);
    let native_ty = {
        let this_actual = this_actual.iter();
        quote!(extern "C-unwind" fn(#(#this_actual,)* #(#param_actuals,)* *const #il2cpp::MethodInfo) -> #ret_actual)
    };

    // Native hook: convert arguments, run the body.
    let hook_this_param = this_actual.as_ref().map(|actual| quote!(this: #actual,));
    let hook_this_arg = this.map(|_| quote!(#il2cpp::ThisParameter::from_actual(this),));
    let inner_inputs = &item.sig.inputs;
    let block = &item.block;
    let unsafety = &item.sig.unsafety;
    let call_inner =
        quote!(inner(#hook_this_arg #(#il2cpp::Parameter::from_actual(#param_names),)*));
    let call_inner = if unsafety.is_some() {
        quote!(unsafe { #call_inner })
    } else {
        call_inner
    };

    // original(): convert back and call the trampoline.
    let original_this_param = this.map(|ty| quote!(this: #ty,));
    let original_this_arg = this.map(|_| quote!(#il2cpp::ThisParameter::into_actual(this),));

    let (class_expr, namespace, class, method) = match &args.target {
        Target::Names {
            namespace,
            class,
            method,
        } => (
            quote!(::std::option::Option::None),
            quote!(#namespace),
            quote!(#class),
            quote!(#method),
        ),
        Target::Method { class, name, .. } => (
            quote!(::std::option::Option::Some(<#class as #il2cpp::Type>::class())),
            quote!(<#class as #il2cpp::Type>::NAMESPACE),
            quote!(<#class as #il2cpp::Type>::CLASS_NAME),
            quote!(#name),
        ),
    };
    let this_check = match this {
        Some(ty) => quote!(#ty),
        None => quote!(()),
    };

    let mod_id = match &args.mod_id {
        Some(id) => quote!(#id),
        None => quote!(::std::env!("CARGO_PKG_NAME")),
    };
    let version = match &args.version {
        Some(version) => quote!(#version),
        None => quote!(::std::env!("CARGO_PKG_VERSION")),
    };
    let before = &args.before;
    let after = &args.after;
    let final_hook = args.is_final.then(|| quote!(.final_hook()));

    let (injected_fn, inject_call) = match &inject {
        Some(ty) => (
            Some(quote! {
                /// The injected object, null while not installed.
                pub fn injected(&'static self) -> #il2cpp::Gc<#ty> {
                    // SAFETY: the slot only holds this type.
                    unsafe { self.state.injected_slot().get::<#ty>() }
                }
            }),
            Some(quote!(let builder = builder.inject::<#ty>(self.state.injected_slot());)),
        ),
        None => (None, None),
    };

    let struct_doc = format!("The type of the affinity hook `{name_str}`.");
    let not_installed = format!("affinity hook `{name_str}` called original() while not installed");

    Ok(quote! {
        #(#cfgs)*
        #(#docs)*
        #[allow(non_upper_case_globals)]
        #vis static #name: #struct_name = #struct_name { state: #private::HookState::new() };

        #(#cfgs)*
        #[doc = #struct_doc]
        #vis struct #struct_name {
            state: #private::HookState,
        }

        #(#cfgs)*
        #[doc(hidden)]
        #[inline(never)]
        extern "C-unwind" fn #hook_fn(
            #hook_this_param
            #(#param_names: #param_actuals,)*
            method: *const #il2cpp::MethodInfo,
        ) -> #ret_actual {
            let _abort_on_panic = #private::AbortOnPanic::new();
            let _method_scope = #private::enter(method);
            #(#others)*
            #unsafety fn inner(#inner_inputs) -> #ret #block
            #il2cpp::Return::into_actual(#call_inner)
        }

        #(#cfgs)*
        impl #struct_name {
            /// Calls the next hook, or the original method.
            ///
            /// # Panics
            /// If the hook is not installed.
            #[allow(clippy::too_many_arguments)]
            pub fn original(&self, #original_this_param #(#param_names: #params,)*) -> #ret {
                let ptr = self.state.original(#not_installed);
                // SAFETY: builder() checked the target against this signature.
                let original = unsafe { ::std::mem::transmute::<*mut ::std::ffi::c_void, #native_ty>(ptr) };
                #il2cpp::Return::from_actual(original(
                    #original_this_arg
                    #(#il2cpp::Parameter::into_actual(#param_names),)*
                    #private::current_method(),
                ))
            }

            #injected_fn

            /// Finds and checks the target, then binds the hook into `container`.
            pub fn install(
                &'static self,
                container: &mut #lapiz::zenject::DiContainer,
            ) -> #lapiz::Result<#lapiz::affinity::HookHandle> {
                self.builder()?.install(container)
            }

            /// Finds and checks the target, returning the builder.
            pub fn builder(&'static self) -> #lapiz::Result<#lapiz::affinity::HookBuilder> {
                let method = #private::resolve::<#this_check, (#(#params,)*), #ret>(
                    #class_expr,
                    #namespace,
                    #class,
                    #method,
                )?;
                // SAFETY: `resolve` checked the method's signature.
                ::std::result::Result::Ok(unsafe {
                    self.builder_for(#lapiz::affinity::HookTarget::Method(method))
                })
            }

            /// A builder for `target`, with this hook's options.
            ///
            /// # Safety
            /// `target` must take this hook's parameters plus a trailing
            /// `const MethodInfo*`.
            pub unsafe fn builder_for(
                &'static self,
                target: #lapiz::affinity::HookTarget,
            ) -> #lapiz::affinity::HookBuilder {
                let builder = unsafe {
                    #lapiz::affinity::HookBuilder::new(
                        #name_str,
                        #hook_fn as *const () as *mut ::std::ffi::c_void,
                        self.state.trampoline(),
                        #lapiz::ModInfo::new(
                            ::std::string::String::from(#mod_id),
                            ::std::string::String::from(#version),
                            0,
                        ),
                        target,
                    )
                }
                #(.before(#before))*
                #(.after(#after))*
                #final_hook;
                #inject_call
                builder
            }
        }

        #(#cfgs)*
        #method_check
    })
}

/// Compares the hook's types with those of the method at compile time, like
/// quest-hook-rs's `#[hook(Class::Method)]`.
fn method_check(args: &HookArgs, item: &ItemFn) -> Option<TokenStream> {
    let Target::Method { method, .. } = &args.target else {
        return None;
    };
    if args.unchecked {
        return None;
    }
    let signature = quote!(::lapiz_rs::affinity::__private::signature);

    let mut types = Vec::new();
    let mut vars = Vec::new();
    let mut checks = Vec::new();
    for (i, input) in item.sig.inputs.iter().enumerate() {
        let FnArg::Typed(arg) = input else {
            unreachable!("rejected by validate")
        };
        let ty = &arg.ty;
        // Spanned like the type, so that errors point at it.
        let var = format_ident!("m{i}", span = ty.span());
        if !has_attr(arg, "untyped") {
            let check = if is_this(arg) {
                quote_spanned!(ty.span()=> check_this)
            } else {
                quote_spanned!(ty.span()=> check_parameter)
            };
            checks.push(quote_spanned!(ty.span()=> #signature::#check::<_, #ty>(#var);));
        }
        types.push(format_ident!("M{i}"));
        vars.push(var);
    }

    // Without a `->` there is no type to point at.
    let (return_ty, return_span) = match &item.sig.output {
        ReturnType::Default => (quote!(()), item.sig.ident.span()),
        ReturnType::Type(_, ty) => (quote!(#ty), ty.span()),
    };
    let return_var = format_ident!("r", span = return_span);
    if !args.untyped_return {
        checks.push(quote_spanned! {return_span=>
            #signature::check_return::<_, #return_ty>(#return_var);
        });
    }

    Some(quote! {
        #[allow(unused_variables)]
        const _: fn() = || {
            use ::std::marker::PhantomData;

            // Infers the types from the method.
            fn signature<F, #(#types,)* R>(_: F) -> (#(PhantomData<#types>,)* PhantomData<R>)
            where
                F: ::std::ops::FnOnce(#(#types),*) -> R,
            {
                (#(PhantomData::<#types>,)* PhantomData)
            }

            let (#(#vars,)* #return_var) = signature(#method);
            #(#checks)*
        };
    })
}

#[cfg(test)]
mod tests {
    use super::{HookArgs, Target, upper_camel};

    fn parse(tokens: proc_macro2::TokenStream) -> syn::Result<HookArgs> {
        syn::parse2(tokens)
    }

    #[test]
    fn parses_names_and_options() {
        let args = parse(quote::quote!(
            "",
            "PauseController",
            "Pause",
            before = "a",
            after = "b",
            after = "c",
            final,
            mod_id = "m",
            version = "1.0.0",
        ))
        .unwrap();
        let Target::Names {
            namespace,
            class,
            method,
        } = &args.target
        else {
            panic!("expected names")
        };
        assert_eq!(
            (namespace.value(), class.value(), method.value()),
            ("".into(), "PauseController".into(), "Pause".into())
        );
        assert_eq!(args.before.len(), 1);
        assert_eq!(args.after.len(), 2);
        assert!(args.is_final);
        let (mod_id, version) = (args.mod_id.unwrap(), args.version.unwrap());
        assert_eq!(quote::quote!(#mod_id).to_string(), "\"m\"");
        assert_eq!(quote::quote!(#version).to_string(), "\"1.0.0\"");
    }

    #[test]
    fn parses_a_method_path() {
        let args = parse(quote::quote!(game::PauseController::Pause)).unwrap();
        let Target::Method { class, name, .. } = &args.target else {
            panic!("expected a path")
        };
        assert_eq!(quote::quote!(#class).to_string(), "game :: PauseController");
        assert_eq!(name, "Pause");

        let args = parse(quote::quote!(Pattern::r#match)).unwrap();
        assert!(matches!(&args.target, Target::Method { name, .. } if name == "match"));
    }

    #[test]
    fn parses_the_options_of_the_signature_check() {
        let args = parse(quote::quote!(Scenes::Load_String1, method = "Load", untyped_return, unchecked)).unwrap();
        assert!(matches!(&args.target, Target::Method { name, .. } if name == "Load"));
        assert!(args.untyped_return);
        assert!(args.unchecked);

        assert!(parse(quote::quote!(A::b, method = "c", method = "d")).is_err());
        // Names have no signature to check against.
        assert!(parse(quote::quote!("", "C", "M", method = "N")).is_err());
        assert!(parse(quote::quote!("", "C", "M", unchecked)).is_err());
        assert!(parse(quote::quote!("", "C", "M", untyped_return)).is_err());
    }

    #[test]
    fn untyped_parameters_need_a_path() {
        let item: syn::ItemFn = syn::parse_quote!(fn hook(#[untyped] value: i32) {});
        assert!(super::expand(parse(quote::quote!("", "C", "M")).unwrap(), item.clone()).is_err());
        assert!(super::expand(parse(quote::quote!(C::M)).unwrap(), item).is_ok());
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(parse(quote::quote!(Pause)).is_err(), "a path needs a class");
        assert!(parse(quote::quote!("", "C", "M", final, final)).is_err());
        assert!(parse(quote::quote!("", "C", "M", mod_id = "a", mod_id = "b")).is_err());
        assert!(parse(quote::quote!("", "C", "M", priority = "a")).is_err());
    }

    #[test]
    fn struct_names_are_upper_camel() {
        assert_eq!(upper_camel("log_pause"), "LogPause");
        assert_eq!(upper_camel("r#type"), "Type");
        assert_eq!(upper_camel("__x__y"), "XY");
    }
}
