//! Helpers shared by the two macros.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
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

/// How the names of a component's properties, or of its methods, are spelled for the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RenameAll {
    /// As written in Rust.
    None,
    /// `table_search` as `tableSearch`, as Livewire's own JavaScript and PHP spell names.
    Camel,
}

impl RenameAll {
    /// Reads the value of `rename_all = ".."`.
    pub(crate) fn parse(value: &syn::LitStr) -> syn::Result<Self> {
        match value.value().as_str() {
            "camelCase" => Ok(Self::Camel),
            "snake_case" => Ok(Self::None),
            _ => Err(syn::Error::new_spanned(
                value,
                "`rename_all` takes \"camelCase\" or \"snake_case\"",
            )),
        }
    }

    /// The name the browser knows `name` by.
    pub(crate) fn apply(self, name: &str) -> String {
        match self {
            Self::None => name.to_owned(),
            Self::Camel => camel(name),
        }
    }
}

/// `table_search` as `tableSearch`.
pub(crate) fn camel(name: &str) -> String {
    let mut camel = String::with_capacity(name.len());
    let mut upper = false;
    for character in name.chars() {
        if character == '_' {
            upper = !camel.is_empty();
        } else if upper {
            camel.extend(character.to_uppercase());
            upper = false;
        } else {
            camel.push(character);
        }
    }
    camel
}

/// Checks a name given with `name = ".."`: a JavaScript identifier of letters, digits and `_`,
/// which doesn't start with `__`, as Livewire's own calls do. A dot would make it a path.
pub(crate) fn check_wire_name(name: &syn::LitStr) -> syn::Result<String> {
    let value = name.value();
    let mut characters = value.chars();
    let starts = characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    if !starts
        || !characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
        || value.starts_with("__")
    {
        return Err(syn::Error::new_spanned(
            name,
            "a name is made of letters, digits and `_`, starts with a letter or one `_`, and has no dots",
        ));
    }
    Ok(value)
}

/// `text` as a JSON string.
pub(crate) fn json_string(text: &str) -> String {
    let mut json = String::with_capacity(text.len() + 2);
    json.push('"');
    for character in text.chars() {
        match character {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                json.push_str(&format!("\\u{:04x}", u32::from(control)));
            }
            other => json.push(other),
        }
    }
    json.push('"');
    json
}

/// The words of a Rust name, for a validation message: `table_search` as `table search`.
pub(crate) fn words(name: &str) -> String {
    name.replace('_', " ").trim().to_owned()
}

/// Whether a field has `#[wireable(unchecked)]`: its type holds no model, though it isn't
/// `Wireable`, such as a type from another crate.
pub(crate) fn unchecked(attrs: &[syn::Attribute]) -> syn::Result<bool> {
    let mut found = false;
    for attribute in attrs
        .iter()
        .filter(|attribute| attribute.path().is_ident("wireable"))
    {
        if !matches!(attribute.meta, syn::Meta::List(_)) {
            return Err(syn::Error::new_spanned(
                attribute,
                "write `#[wireable(unchecked)]`",
            ));
        }
        attribute.parse_nested_meta(|meta| {
            if meta.path.is_ident("unchecked") {
                found = true;
                Ok(())
            } else {
                Err(meta.error("write `#[wireable(unchecked)]`"))
            }
        })?;
    }
    Ok(found)
}

/// Statements that fail to compile when `ty`, if `itself` is set, or a type it is written with
/// is a model: for a `#[wireable(unchecked)]` field, which vouches for a type from another
/// crate, not for a model that the field's own type names. A `ModelKey<T>` keeps its model by
/// its key, so its `T` isn't looked into.
pub(crate) fn model_probes(ty: &Type, itself: bool) -> Vec<TokenStream> {
    fn collect(ty: &Type, itself: bool, probes: &mut Vec<TokenStream>) {
        let lw = krate();
        if itself {
            probes.push(quote_spanned! {ty.span()=>
                let _: #lw::__private::NotAModel =
                    (&&#lw::__private::ModelProbe::<#ty>::new()).livewire_model_check();
            });
        }
        for inner in inner_types(ty) {
            collect(inner, true, probes);
        }
    }
    let mut probes = Vec::new();
    collect(ty, itself, &mut probes);
    probes
}

/// `T` of `Option<T>` and `Vec<T>`, where a component's property may hold a model.
pub(crate) fn option_or_vec_inner(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != "Option" && segment.ident != "Vec" {
        return None;
    }
    match &segment.arguments {
        PathArguments::AngleBracketed(arguments) if arguments.args.len() == 1 => {
            match arguments.args.first()? {
                GenericArgument::Type(inner) => Some(inner),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The types `ty` is written with, one level down: generic arguments, tuple items, array items
/// and references' targets.
fn inner_types(ty: &Type) -> Vec<&Type> {
    match ty {
        Type::Path(path) => {
            let Some(segment) = path.path.segments.last() else {
                return Vec::new();
            };
            if segment.ident == "ModelKey" {
                return Vec::new();
            }
            match &segment.arguments {
                PathArguments::AngleBracketed(arguments) => arguments
                    .args
                    .iter()
                    .filter_map(|argument| match argument {
                        GenericArgument::Type(inner) => Some(inner),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            }
        }
        Type::Tuple(tuple) => tuple.elems.iter().collect(),
        Type::Array(array) => vec![&array.elem],
        Type::Slice(slice) => vec![&slice.elem],
        Type::Reference(reference) => vec![&reference.elem],
        Type::Paren(paren) => vec![&paren.elem],
        Type::Group(group) => vec![&group.elem],
        _ => Vec::new(),
    }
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
    fn names_are_spelled_for_the_browser() {
        assert_eq!(camel("table_search"), "tableSearch");
        assert_eq!(camel("is_table_loaded"), "isTableLoaded");
        assert_eq!(camel("page_2"), "page2");
        assert_eq!(camel("search"), "search");
        assert_eq!(camel("_private_ish"), "privateIsh");
        assert_eq!(camel("trailing_"), "trailing");
        assert_eq!(RenameAll::None.apply("table_search"), "table_search");
        let good: syn::LitStr = syn::parse_quote!("mountAction");
        assert_eq!(check_wire_name(&good).unwrap(), "mountAction");
        for bad in [
            "",
            "form.email",
            "__dispatch",
            "$refresh",
            "9lives",
            "a-b",
            "with space",
        ] {
            let name = syn::LitStr::new(bad, proc_macro2::Span::call_site());
            assert!(check_wire_name(&name).is_err(), "{bad}");
        }
    }

    #[test]
    fn text_is_written_as_json() {
        assert_eq!(json_string("all"), "\"all\"");
        assert_eq!(json_string(""), "\"\"");
        assert_eq!(json_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(
            json_string("line\nbreak\ttab\r"),
            "\"line\\nbreak\\ttab\\r\""
        );
        assert_eq!(json_string("nul\0bell\u{7}"), "\"nul\\u0000bell\\u0007\"");
        assert_eq!(json_string("caf\u{e9} '"), "\"caf\u{e9} '\"");
    }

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
