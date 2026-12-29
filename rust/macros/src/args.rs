//! Parses the arguments of `#[affinity_hook(...)]`.

use quote::ToTokens;
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::{Error, Expr, Ident, LitStr, Path, Token};

/// What the hook replaces.
pub enum Target {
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
    pub target: Target,
    pub mod_id: Option<Expr>,
    pub version: Option<Expr>,
    pub before: Vec<Expr>,
    pub after: Vec<Expr>,
    pub is_final: bool,
    /// Don't check the signature at compile time.
    pub unchecked: bool,
    /// Don't check the return type at compile time.
    pub untyped_return: bool,
}

/// For options about the compile-time check, on a hook that has none.
pub fn needs_path(tokens: impl ToTokens) -> Error {
    Error::new_spanned(
        tokens,
        "this only applies to hooks that target a path, such as `Class::Method`",
    )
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

#[cfg(test)]
mod tests {
    use super::{HookArgs, Target};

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
    fn rejects_bad_arguments() {
        assert!(parse(quote::quote!(Pause)).is_err(), "a path needs a class");
        assert!(parse(quote::quote!("", "C", "M", final, final)).is_err());
        assert!(parse(quote::quote!("", "C", "M", mod_id = "a", mod_id = "b")).is_err());
        assert!(parse(quote::quote!("", "C", "M", priority = "a")).is_err());
    }
}
