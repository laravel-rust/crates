//! Helpers shared by the two macros.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{FnArg, GenericArgument, PathArguments, ReturnType, Signature, Type};

/// The path the generated code reaches the runtime through.
pub(crate) fn krate() -> TokenStream {
    quote!(::laravel_livewire)
}

/// An identifier's name without the `r#` of a raw identifier.
pub(crate) fn name_of(ident: &syn::Ident) -> String {
    let name = ident.to_string();
    name.strip_prefix("r#").map_or(name.clone(), str::to_owned)
}

/// Whether a type is `&Request` (any path that ends in `Request`), the parameter that receives
/// the current request instead of a value from the browser.
pub(crate) fn is_request(ty: &Type) -> bool {
    let Type::Reference(reference) = ty else {
        return false;
    };
    if reference.mutability.is_some() {
        return false;
    }
    match &*reference.elem {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "Request" && segment.arguments.is_none()),
        _ => false,
    }
}

/// The method's parameters after `self`, with their names and types.
pub(crate) fn parameters(sig: &Signature) -> syn::Result<Vec<(String, Type)>> {
    let mut parameters = Vec::new();
    for input in &sig.inputs {
        match input {
            FnArg::Receiver(_) => {}
            FnArg::Typed(typed) => {
                let name = match &*typed.pat {
                    syn::Pat::Ident(ident) => name_of(&ident.ident),
                    syn::Pat::Wild(_) => "_".to_owned(),
                    other => {
                        return Err(syn::Error::new_spanned(
                            other,
                            "Livewire methods take named parameters, such as `id: i64`",
                        ));
                    }
                };
                parameters.push((name, (*typed.ty).clone()));
            }
        }
    }
    Ok(parameters)
}

/// The receiver of a method: `None` without `self`, `Some(true)` for `&mut self`.
pub(crate) fn receiver(sig: &Signature) -> Option<bool> {
    match sig.inputs.first() {
        Some(FnArg::Receiver(receiver)) if receiver.reference.is_some() => {
            Some(receiver.mutability.is_some())
        }
        _ => None,
    }
}

/// Whether the method returns a `Result`, such as `laravel::Result<()>`.
pub(crate) fn returns_result(sig: &Signature) -> bool {
    result_inner(&sig.output).is_some()
}

/// The `T` of a `Result<T>` return type.
pub(crate) fn result_inner(output: &ReturnType) -> Option<&Type> {
    let ReturnType::Type(_, ty) = output else {
        return None;
    };
    let Type::Path(path) = &**ty else {
        return None;
    };
    let last = path.path.segments.last()?;
    if last.ident != "Result" {
        return None;
    }
    match &last.arguments {
        PathArguments::AngleBracketed(arguments) => {
            arguments.args.iter().find_map(|argument| match argument {
                GenericArgument::Type(ty) => Some(ty),
                _ => None,
            })
        }
        _ => None,
    }
}

/// Whether the method returns a value other than `()`.
pub(crate) fn returns_value(sig: &Signature) -> bool {
    match &sig.output {
        ReturnType::Default => false,
        ReturnType::Type(_, ty) => !matches!(&**ty, Type::Tuple(tuple) if tuple.elems.is_empty()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_parameters_are_recognized() {
        let request: Type = syn::parse_quote!(&Request);
        let full: Type = syn::parse_quote!(&laravel::http::Request);
        let owned: Type = syn::parse_quote!(Request);
        let other: Type = syn::parse_quote!(&str);
        assert!(is_request(&request));
        assert!(is_request(&full));
        assert!(!is_request(&owned));
        assert!(!is_request(&other));
    }

    #[test]
    fn result_types_are_recognized() {
        let sig: Signature = syn::parse_quote!(fn a(&self) -> laravel::Result<Vec<Post>>);
        assert!(returns_result(&sig));
        let inner = result_inner(&sig.output).unwrap();
        assert_eq!(quote!(#inner).to_string(), "Vec < Post >");
        let plain: Signature = syn::parse_quote!(fn b(&self) -> i64);
        assert!(!returns_result(&plain));
        assert!(returns_value(&plain));
        let unit: Signature = syn::parse_quote!(fn c(&mut self));
        assert!(!returns_value(&unit));
        assert_eq!(receiver(&unit), Some(true));
    }
}
