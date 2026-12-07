//! `#[derive(Component)]`: a component's public properties.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Attribute, Data, DataStruct, DeriveInput, Fields, Ident, Meta, Type, Visibility};

use crate::util::{krate, name_of};

struct Property<'a> {
    ident: &'a Ident,
    name: String,
    ty: &'a Type,
    locked: bool,
    rules: Vec<&'a Attribute>,
}

pub(crate) fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "a Livewire component can't be generic: the browser names it, so it must be one type",
        ));
    }
    let Data::Struct(DataStruct {
        fields: Fields::Named(fields),
        ..
    }) = &input.data
    else {
        return Err(syn::Error::new_spanned(
            input,
            "`#[derive(Component)]` needs a struct with named fields",
        ));
    };
    if let Some(attribute) = input.attrs.iter().find(|attribute| {
        attribute.path().is_ident("locked") || attribute.path().is_ident("validate")
    }) {
        return Err(syn::Error::new_spanned(
            attribute,
            "put `#[locked]` and `#[validate(..)]` on the fields they protect",
        ));
    }

    let mut properties = Vec::new();
    for field in &fields.named {
        let ident = field.ident.as_ref().expect("named field");
        let locked = field
            .attrs
            .iter()
            .find(|attribute| attribute.path().is_ident("locked"));
        let rules: Vec<&Attribute> = field
            .attrs
            .iter()
            .filter(|attribute| attribute.path().is_ident("validate"))
            .collect();
        if let Some(locked) = locked
            && !matches!(locked.meta, Meta::Path(_))
        {
            return Err(syn::Error::new_spanned(
                locked,
                "write `#[locked]` without arguments",
            ));
        }
        if !matches!(field.vis, Visibility::Public(_)) {
            if let Some(attribute) = locked.or_else(|| rules.first().copied()) {
                return Err(syn::Error::new_spanned(
                    attribute,
                    "only `pub` fields are public properties: a private field never reaches the browser, so it needs no `#[locked]` or `#[validate]`",
                ));
            }
            continue;
        }
        properties.push(Property {
            ident,
            name: name_of(ident),
            ty: &field.ty,
            locked: locked.is_some(),
            rules,
        });
    }

    let lw = krate();
    let name = &input.ident;
    let kind = |ty: &Type| quote!((&&&&#lw::__private::Kind::<#ty>::new()));

    let infos = properties.iter().map(|property| {
        let name = &property.name;
        let locked = property.locked;
        let validated = !property.rules.is_empty();
        quote!(#lw::PropertyInfo::new(#name, #locked, #validated))
    });
    let is_model = properties.iter().map(|property| {
        let name = &property.name;
        let kind = kind(property.ty);
        quote!(#name => #kind.is_model(),)
    });
    let dehydrate = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        let kind = kind(property.ty);
        quote!(data.insert(::std::string::String::from(#name), #kind.dehydrate(&self.#ident)?);)
    });
    let template = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        let kind = kind(property.ty);
        quote!(data.insert(::std::string::String::from(#name), #kind.template(&self.#ident)?);)
    });
    let hydrate = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        let kind = kind(property.ty);
        quote! {
            if let ::core::option::Option::Some(raw) = data.get(#name) {
                self.#ident = #kind.hydrate(raw).await?;
            }
        }
    });
    let get = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        let kind = kind(property.ty);
        quote!(#name => ::core::option::Option::Some(#kind.plain(&self.#ident)),)
    });
    let set = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        let kind = kind(property.ty);
        quote! {
            #name => {
                self.#ident = #kind.read_input(value).await?;
                ::core::result::Result::Ok(())
            }
        }
    });
    let reset = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        quote! {
            #name => {
                self.#ident = <Self as ::core::default::Default>::default().#ident;
                true
            }
        }
    });
    let validate = validation(name, &properties);

    Ok(quote! {
        const _: () = {
            #[allow(unused_imports)]
            use #lw::__private::{ModelKind as _, ModelListKind as _, OptionalModelKind as _, PlainKind as _};

            #[automatically_derived]
            impl #lw::Properties for #name {
                fn properties() -> &'static [#lw::PropertyInfo] {
                    const PROPERTIES: &[#lw::PropertyInfo] = &[#(#infos),*];
                    PROPERTIES
                }

                #[allow(unused_variables)]
                fn is_model_property(&self, name: &str) -> bool {
                    match name {
                        #(#is_model)*
                        _ => false,
                    }
                }

                fn dehydrate_properties(&self) -> ::laravel::Result<#lw::__private::Map> {
                    let mut data = #lw::__private::Map::new();
                    #(#dehydrate)*
                    ::core::result::Result::Ok(data)
                }

                fn template_properties(&self) -> ::laravel::Result<#lw::__private::Map> {
                    let mut data = #lw::__private::Map::new();
                    #(#template)*
                    ::core::result::Result::Ok(data)
                }

                #[allow(unused_variables)]
                fn hydrate_properties<'a>(
                    &'a mut self,
                    data: &'a #lw::__private::Map,
                ) -> #lw::__private::BoxFuture<'a, ::laravel::Result<()>> {
                    ::std::boxed::Box::pin(async move {
                        #(#hydrate)*
                        ::core::result::Result::Ok(())
                    })
                }

                fn get_property(&self, name: &str) -> ::core::option::Option<::laravel::Result<#lw::__private::Value>> {
                    match name {
                        #(#get)*
                        _ => ::core::option::Option::None,
                    }
                }

                #[allow(unused_variables)]
                fn set_property<'a>(
                    &'a mut self,
                    name: &'a str,
                    value: #lw::__private::Value,
                ) -> #lw::__private::BoxFuture<'a, ::core::result::Result<(), #lw::InputError>> {
                    ::std::boxed::Box::pin(async move {
                        match name {
                            #(#set)*
                            _ => ::core::result::Result::Err(#lw::InputError::unknown(name)),
                        }
                    })
                }

                fn reset_property(&mut self, name: &str) -> bool {
                    match name {
                        #(#reset)*
                        _ => false,
                    }
                }

                #validate
            }
        };
    })
}

/// `validate_properties`: the `#[validate(..)]` fields copied into a struct of their own, which
/// derives Laravel Rust's `Validate` with the same rules.
fn validation(name: &Ident, properties: &[Property<'_>]) -> TokenStream {
    let lw = krate();
    let validated: Vec<&Property<'_>> = properties
        .iter()
        .filter(|property| !property.rules.is_empty())
        .collect();
    if validated.is_empty() {
        return quote! {
            fn validate_properties(
                &self,
            ) -> #lw::__private::BoxFuture<'_, ::core::result::Result<(), ::laravel::validation::ValidationError>> {
                ::std::boxed::Box::pin(::core::future::ready(::core::result::Result::Ok(())))
            }
        };
    }

    let rules_struct = format_ident!("__{}Rules", name);
    let fields = validated.iter().map(|property| {
        let (ident, ty) = (property.ident, property.ty);
        let rules = &property.rules;
        quote!(#(#rules)* #ident: #ty,)
    });
    let clones = validated.iter().map(|property| {
        let ident = property.ident;
        quote!(#ident: ::core::clone::Clone::clone(&self.#ident),)
    });

    quote! {
        fn validate_properties(
            &self,
        ) -> #lw::__private::BoxFuture<'_, ::core::result::Result<(), ::laravel::validation::ValidationError>> {
            #[derive(::laravel::validation::Validate)]
            #[allow(dead_code, non_camel_case_types, clippy::all)]
            struct #rules_struct {
                #(#fields)*
            }

            let rules = #rules_struct { #(#clones)* };

            ::std::boxed::Box::pin(async move { ::laravel::validation::Validate::validate(&rules).await })
        }
    }
}
