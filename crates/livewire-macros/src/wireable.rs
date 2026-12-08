//! `#[derive(Wireable)]`: a struct or an enum that may travel in a component's state.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Attribute, Data, DeriveInput, Field, Fields, GenericParam};

use crate::util::{krate, model_probes, unchecked};

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    if let Some(attribute) = input
        .attrs
        .iter()
        .find(|attribute| attribute.path().is_ident("wireable"))
    {
        return Err(syn::Error::new_spanned(
            attribute,
            "put `#[wireable(unchecked)]` on the field whose type it is about",
        ));
    }
    let fields: Vec<&Field> = match &input.data {
        Data::Struct(data) => all(&data.fields),
        Data::Enum(data) => data
            .variants
            .iter()
            .flat_map(|variant| all(&variant.fields))
            .collect(),
        Data::Union(_) => {
            return Err(syn::Error::new_spanned(
                input,
                "`#[derive(Wireable)]` needs a struct or an enum",
            ));
        }
    };

    let lw = krate();
    let mut checks = Vec::new();
    for field in fields {
        // A field that serde skips doesn't travel...
        if serde_skips(&field.attrs) {
            continue;
        }
        let ty = &field.ty;
        if unchecked(&field.attrs)? {
            // Taken as it is, but not with a model that the type itself names...
            checks.extend(model_probes(ty, true));
            continue;
        }
        checks.push(quote_spanned! {ty.span()=>
            #lw::__private::wireable::<#ty>();
        });
    }
    // What serde converts the type from and into travels in its place...
    for ty in serde_conversions(&input.attrs)? {
        checks.push(quote_spanned! {ty.span()=>
            #lw::__private::wireable::<#ty>();
        });
    }

    // Every type parameter travels too, as with serde's derives...
    let mut generics = input.generics.clone();
    let parameters: Vec<syn::Ident> = generics
        .params
        .iter()
        .filter_map(|parameter| match parameter {
            GenericParam::Type(parameter) => Some(parameter.ident.clone()),
            _ => None,
        })
        .collect();
    if !parameters.is_empty() {
        let predicates = &mut generics.make_where_clause().predicates;
        for parameter in parameters {
            predicates.push(syn::parse_quote!(#parameter: #lw::Wireable));
        }
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    let name = &input.ident;

    Ok(quote! {
        const _: () = {
            #[automatically_derived]
            impl #impl_generics #lw::__private::Sealed for #name #ty_generics #where_clause {}

            #[automatically_derived]
            impl #impl_generics #lw::Wireable for #name #ty_generics #where_clause {}

            #[allow(dead_code, clippy::extra_unused_type_parameters, clippy::let_underscore_untyped)]
            fn __livewire_wireable #impl_generics () #where_clause {
                #[allow(unused_imports)]
                use #lw::__private::{ModelCheckModel as _, ModelCheckPlain as _};

                // A model travels as its route key, never as it is...
                let _: #lw::__private::NotAModel =
                    (&&#lw::__private::ModelProbe::<#name #ty_generics>::new()).livewire_model_check();
                #(#checks)*
            }
        };
    })
}

fn all(fields: &Fields) -> Vec<&Field> {
    fields.iter().collect()
}

/// The types of a container's `#[serde(from = "..")]`, `try_from` and `into`: the type travels
/// as those.
fn serde_conversions(attrs: &[Attribute]) -> syn::Result<Vec<syn::Type>> {
    let mut types = Vec::new();
    for attribute in attrs
        .iter()
        .filter(|attribute| attribute.path().is_ident("serde"))
    {
        let mut found: Vec<syn::LitStr> = Vec::new();
        // Other serde arguments, with or without values, are none of this derive's business...
        let _ = attribute.parse_nested_meta(|meta| {
            let converts = ["from", "try_from", "into"]
                .iter()
                .any(|name| meta.path.is_ident(name));
            if meta.input.peek(syn::Token![=]) {
                let value: syn::Expr = meta.value()?.parse()?;
                if converts
                    && let syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(text),
                        ..
                    }) = value
                {
                    found.push(text);
                }
            } else if meta.input.peek(syn::token::Paren) {
                let content;
                syn::parenthesized!(content in meta.input);
                let _: TokenStream = content.parse()?;
            }
            Ok(())
        });
        for text in found {
            types.push(text.parse::<syn::Type>()?);
        }
    }
    Ok(types)
}

/// Whether the field has `#[serde(skip)]`, so that it is neither written nor read.
fn serde_skips(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter(|attribute| attribute.path().is_ident("serde"))
        .any(|attribute| {
            let mut skips = false;
            // Other serde arguments, with or without values, are none of this derive's business...
            let _ = attribute.parse_nested_meta(|meta| {
                if meta.path.is_ident("skip") {
                    skips = true;
                }
                if meta.input.peek(syn::Token![=]) {
                    let _: syn::Expr = meta.value()?.parse()?;
                } else if meta.input.peek(syn::token::Paren) {
                    let content;
                    syn::parenthesized!(content in meta.input);
                    let _: TokenStream = content.parse()?;
                }
                Ok(())
            });
            skips
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(item: &str) -> Vec<Field> {
        let item: syn::ItemStruct = syn::parse_str(item).unwrap();
        item.fields.into_iter().collect()
    }

    #[test]
    fn skipped_and_unchecked_fields_are_told_apart() {
        let fields = fields(
            "struct Line {
                #[serde(skip)] cache: Cache,
                #[serde(default, rename = \"p\")] price: i64,
                #[wireable(unchecked)] total: Money,
                #[serde(skip_serializing_if = \"Option::is_none\")] note: Option<String>,
                #[wireable(checked)] wrong: Money,
                #[wireable] bare: Money,
            }",
        );
        assert!(serde_skips(&fields[0].attrs));
        assert!(!serde_skips(&fields[1].attrs));
        assert!(!serde_skips(&fields[3].attrs));
        assert!(unchecked(&fields[2].attrs).unwrap());
        assert!(!unchecked(&fields[0].attrs).unwrap());
        assert!(unchecked(&fields[4].attrs).is_err());
        assert!(unchecked(&fields[5].attrs).is_err());
    }

    #[test]
    fn every_field_that_travels_is_checked() {
        let input: DeriveInput = syn::parse_str(
            "enum Slot<T> {
                Empty,
                One(Note),
                Two { first: T, #[wireable(unchecked)] second: Money, #[serde(skip)] third: Cache },
            }",
        )
        .unwrap();
        let output = expand(&input).unwrap().to_string();
        assert!(output.contains("wireable :: < Note >"), "{output}");
        assert!(output.contains("wireable :: < T >"), "{output}");
        // An unchecked field is taken as it is, unless its type names a model...
        assert!(!output.contains("wireable :: < Money >"), "{output}");
        assert!(output.contains("ModelProbe :: < Money >"), "{output}");
        assert!(!output.contains("< Cache >"), "{output}");
        // A type parameter travels too, and the type itself is checked not to be a model.
        assert!(
            output.contains("T : :: laravel_livewire :: Wireable"),
            "{output}"
        );
        assert!(output.contains("ModelProbe :: < Slot < T > >"), "{output}");

        let union: DeriveInput = syn::parse_str("union Bits { a: u32, b: f32 }").unwrap();
        assert!(expand(&union).is_err());
    }

    #[test]
    fn what_serde_converts_through_is_checked_too() {
        let input: DeriveInput = syn::parse_str(
            "#[serde(rename_all = \"camelCase\", from = \"Raw\", into = \"Vec<Raw>\")]
            struct Safe { key: i64 }",
        )
        .unwrap();
        let output = expand(&input).unwrap().to_string();
        assert!(output.contains("wireable :: < Raw >"), "{output}");
        assert!(output.contains("wireable :: < Vec < Raw > >"), "{output}");
    }
}
