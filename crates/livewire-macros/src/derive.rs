//! `#[derive(Component)]`: a component's public properties.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt as _;
use syn::parse::ParseStream;
use syn::spanned::Spanned;
use syn::{
    Attribute, Data, DataStruct, DeriveInput, Fields, Ident, Lit, LitStr, Meta, Token, Type,
    Visibility,
};

use crate::util::{
    RenameAll, check_wire_name, json_string, krate, model_probes, name_of, option_or_vec_inner,
    unchecked, words,
};

struct Property<'a> {
    ident: &'a Ident,
    /// The name the browser, templates and error messages know the property by.
    name: String,
    /// The field's name in Rust.
    field: String,
    ty: &'a Type,
    locked: bool,
    /// `#[wireable(unchecked)]`: the type holds no model, though it isn't `Wireable`.
    unchecked: bool,
    rules: Vec<&'a Attribute>,
    url: Option<Url>,
}

/// `#[url(as = "q", history, keep, except = "")]`.
#[derive(Default)]
struct Url {
    alias: Option<String>,
    history: Option<bool>,
    keep: bool,
    /// The value that stays out of the query string, as JSON.
    except: Option<String>,
}

impl Url {
    fn parse(attribute: &Attribute) -> syn::Result<Self> {
        let mut url = Self::default();
        if matches!(attribute.meta, Meta::Path(_)) {
            return Ok(url);
        }
        attribute.parse_args_with(|input: ParseStream<'_>| {
            while !input.is_empty() {
                // `as` is a keyword, so the options are read as any identifier...
                let option = input.call(Ident::parse_any)?;
                let flag = |input: ParseStream<'_>| -> syn::Result<bool> {
                    if input.peek(Token![=]) {
                        input.parse::<Token![=]>()?;
                        Ok(input.parse::<syn::LitBool>()?.value)
                    } else {
                        Ok(true)
                    }
                };
                match option.to_string().as_str() {
                    "as" => {
                        input.parse::<Token![=]>()?;
                        let alias: LitStr = input.parse()?;
                        let value = alias.value();
                        if value.is_empty()
                            || !value.chars().all(|character| {
                                character.is_ascii_alphanumeric() || "_-.".contains(character)
                            })
                        {
                            return Err(syn::Error::new_spanned(
                                alias,
                                "a query string name is made of letters, digits, `_`, `-` and `.`",
                            ));
                        }
                        url.alias = Some(value);
                    }
                    "history" => url.history = Some(flag(input)?),
                    "keep" => url.keep = flag(input)?,
                    "except" => {
                        input.parse::<Token![=]>()?;
                        let negative = input.parse::<Option<Token![-]>>()?.is_some();
                        let sign = if negative { "-" } else { "" };
                        let literal: Lit = input.parse()?;
                        // As JSON, which is what livewire.js compares the property's value to...
                        url.except = Some(match &literal {
                            Lit::Str(text) if !negative => json_string(&text.value()),
                            Lit::Int(number) => format!("{sign}{}", number.base10_digits()),
                            Lit::Float(number)
                                if number.base10_parse::<f64>().is_ok_and(f64::is_finite) =>
                            {
                                format!("{sign}{}", number.base10_parse::<f64>()?)
                            }
                            Lit::Bool(flag) if !negative => flag.value.to_string(),
                            _ => {
                                return Err(syn::Error::new_spanned(
                                    literal,
                                    "`except` takes text, a number, `true` or `false`",
                                ));
                            }
                        });
                    }
                    _ => {
                        return Err(syn::Error::new_spanned(
                            option,
                            "`#[url]` takes `as = \"..\"`, `history`, `keep` and `except = ..`",
                        ));
                    }
                }
                if !input.is_empty() {
                    input.parse::<Token![,]>()?;
                }
            }
            Ok(())
        })?;
        Ok(url)
    }
}

/// `#[livewire(rename_all = "camelCase")]` on the struct, `#[livewire(name = "..")]` on a field.
fn livewire_option(attrs: &[Attribute], option: &str) -> syn::Result<Option<LitStr>> {
    let mut found = None;
    for attribute in attrs
        .iter()
        .filter(|attribute| attribute.path().is_ident("livewire"))
    {
        attribute.parse_nested_meta(|meta| {
            if meta.path.is_ident(option) {
                found = Some(meta.value()?.parse::<LitStr>()?);
                Ok(())
            } else {
                Err(meta.error(format!("expected `{option} = \"..\"`")))
            }
        })?;
    }
    Ok(found)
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
        attribute.path().is_ident("locked")
            || attribute.path().is_ident("validate")
            || attribute.path().is_ident("wireable")
            || attribute.path().is_ident("url")
    }) {
        return Err(syn::Error::new_spanned(
            attribute,
            "put `#[locked]`, `#[validate(..)]`, `#[url]` and `#[wireable(unchecked)]` on the fields they are about",
        ));
    }
    let rename_all = match livewire_option(&input.attrs, "rename_all")? {
        Some(value) => RenameAll::parse(&value)?,
        None => RenameAll::None,
    };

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
        let unchecked_attribute = field
            .attrs
            .iter()
            .find(|attribute| attribute.path().is_ident("wireable"));
        let unchecked = unchecked(&field.attrs)?;
        let url_attribute = field
            .attrs
            .iter()
            .find(|attribute| attribute.path().is_ident("url"));
        let named_attribute = field
            .attrs
            .iter()
            .find(|attribute| attribute.path().is_ident("livewire"));
        if !matches!(field.vis, Visibility::Public(_)) {
            if let Some(attribute) = locked
                .or_else(|| rules.first().copied())
                .or(unchecked_attribute)
                .or(url_attribute)
                .or(named_attribute)
            {
                return Err(syn::Error::new_spanned(
                    attribute,
                    "only `pub` fields are public properties: a private field never reaches the browser, so it needs no `#[locked]`, `#[validate]`, `#[url]`, `#[livewire]` or `#[wireable]`",
                ));
            }
            continue;
        }
        let rust_name = name_of(ident);
        let name = match livewire_option(&field.attrs, "name")? {
            Some(name) => check_wire_name(&name)?,
            None => rename_all.apply(&rust_name),
        };
        if let Some(other) = properties
            .iter()
            .find(|other: &&Property<'_>| other.name == name)
        {
            return Err(syn::Error::new_spanned(
                ident,
                format!(
                    "`{rust_name}` and `{}` would both be `{name}` to the browser: name one with `#[livewire(name = \"..\")]`",
                    other.field
                ),
            ));
        }
        let url = url_attribute.map(Url::parse).transpose()?;
        // Two properties under one name of the query string would both take its value...
        if let Some(url) = &url {
            let in_query = url.alias.as_ref().unwrap_or(&name);
            let taken = properties.iter().find(|other: &&Property<'_>| {
                other
                    .url
                    .as_ref()
                    .is_some_and(|theirs| theirs.alias.as_ref().unwrap_or(&other.name) == in_query)
            });
            if let Some(other) = taken {
                return Err(syn::Error::new_spanned(
                    ident,
                    format!(
                        "`{rust_name}` and `{}` would both be `{in_query}` in the query string: give one another name with `#[url(as = \"..\")]`",
                        other.field
                    ),
                ));
            }
        }
        properties.push(Property {
            ident,
            name,
            field: rust_name,
            ty: &field.ty,
            locked: locked.is_some(),
            unchecked,
            rules,
            url,
        });
    }
    // Rust code names a property either way, by the browser's name or by its field's. A name
    // for the browser that is another property's field would make such a name mean both, and
    // a check in `authorize` would answer for the wrong one...
    for property in &properties {
        if property.name != property.field
            && properties.iter().any(|other| other.field == property.name)
        {
            return Err(syn::Error::new_spanned(
                property.ident,
                format!(
                    "`{name}` is the browser's name of `{field}` and the name of another field: code that names a property, such as a check in `authorize`, couldn't tell the two apart. Give one of them another name",
                    name = property.name,
                    field = property.field
                ),
            ));
        }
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
        quote!(data.insert(::std::string::String::from(#name), #lw::__private::dehydrated(#name, #kind.dehydrate(&self.#ident))?);)
    });
    let template = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        let kind = kind(property.ty);
        quote!(data.insert(::std::string::String::from(#name), #kind.template(&self.#ident)?);)
    });
    let hydrate = properties.iter().map(|property| {
        let (name, ident) = (&property.name, property.ident);
        let kind = kind(property.ty);
        // State that lacks a property was signed for another version of the component, such
        // as one from before the property was renamed: it is refused, not filled with defaults...
        quote! {
            match data.get(#name) {
                ::core::option::Option::Some(raw) => self.#ident = #kind.hydrate(raw).await?,
                ::core::option::Option::None => {
                    return ::core::result::Result::Err(#lw::__private::stale_state(#name));
                }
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
                let next = #kind.read_input(value, #name).await?;
                #kind.admit(&self.#ident, &next)?;
                self.#ident = next;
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
    let fields = properties.iter().map(|property| {
        let (name, field) = (&property.name, &property.field);
        quote!((#name, #field))
    });
    let option = |value: Option<&String>| match value {
        Some(value) => quote!(::core::option::Option::Some(#value)),
        None => quote!(::core::option::Option::None),
    };
    let url_properties: Vec<TokenStream> = properties
        .iter()
        .filter_map(|property| {
            let url = property.url.as_ref()?;
            let name = &property.name;
            let alias = option(url.alias.as_ref());
            let history = match url.history {
                Some(history) => quote!(::core::option::Option::Some(#history)),
                None => quote!(::core::option::Option::None),
            };
            let keep = url.keep;
            let except = option(url.except.as_ref());
            Some(quote!(#lw::UrlProperty::__new(#name, #alias, #history, #keep, #except)))
        })
        .collect();
    let url_bindings = properties
        .iter()
        .filter(|property| property.url.is_some())
        .enumerate()
        .map(|(index, property)| {
            let (ident, ty) = (property.ident, property.ty);
            // A model's kind returns what `bound_to_url` doesn't take: no `#[url]` on models...
            quote_spanned! {ty.span()=>
                #lw::__private::bound_to_url((&&&&#lw::__private::Kind::<#ty>::new()).url_bindings(
                    &self.#ident,
                    &<Self as #lw::Properties>::url_properties()[#index],
                    &mut bindings,
                ));
            }
        });
    let validate = validation(name, &properties);
    // A model travels as its key. Everything else travels as it is, so it has to be `Wireable`,
    // which no model is, wherever in the type it sits...
    let travel_checks = properties.iter().map(|property| {
        let ty = property.ty;
        if property.unchecked {
            // Taken as it is, but not with a model that the type itself names: the property may
            // be a model, an `Option` of one or a `Vec` of them, and holds none anywhere else...
            let probes = model_probes(option_or_vec_inner(ty).unwrap_or(ty), false);
            return quote!(#(#probes)*);
        }
        quote_spanned! {ty.span()=>
            (&&&&#lw::__private::Kind::<#ty>::new()).travels().wireable();
        }
    });

    Ok(quote! {
        const _: () = {
            #[allow(unused_imports)]
            use #lw::__private::{
                AdmitsPaginators as _, AdmitsPlain as _, ModelCheckModel as _,
                ModelCheckPlain as _, ModelKind as _, ModelListKind as _, OptionalModelKind as _,
                PlainKind as _, TravelsModel as _, TravelsPlain as _, UrlModel as _,
                UrlPaginators as _, UrlPlain as _,
            };

            // First, so that a property which can't travel says so before anything else...
            #[allow(dead_code, clippy::let_underscore_untyped)]
            fn __livewire_properties_travel() {
                #(#travel_checks)*
            }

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

                fn __fields() -> &'static [(&'static str, &'static str)] {
                    const FIELDS: &[(&str, &str)] = &[#(#fields),*];
                    FIELDS
                }

                fn url_properties() -> &'static [#lw::UrlProperty] {
                    const URL: &[#lw::UrlProperty] = &[#(#url_properties),*];
                    URL
                }

                #[allow(unused_mut)]
                fn url_bindings(&self) -> ::std::vec::Vec<#lw::UrlBinding> {
                    let mut bindings = ::std::vec::Vec::new();
                    #(#url_bindings)*
                    bindings
                }

                #validate
            }

        };
    })
}

/// `validate_properties` and `validate_property`: the `#[validate(..)]` fields copied into
/// structs of their own, which derive Laravel Rust's `Validate` for the same rules. The rules
/// check every property's value, so a rule that reads another field finds it, whether that
/// field has rules or not.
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

            fn validate_property(
                &self,
                _name: &str,
            ) -> #lw::__private::BoxFuture<'_, ::core::result::Result<(), ::laravel::validation::ValidationError>> {
                ::std::boxed::Box::pin(::core::future::ready(::core::result::Result::Ok(())))
            }
        };
    }

    // Form objects are checked on their own, the other properties together: a form's rules
    // against the form's own value, as Livewire checks a form object, so that its messages call
    // its fields by their own names...
    let rules_struct = format_ident!("__{}Rules", name);
    let fields: Vec<TokenStream> = validated
        .iter()
        .filter(|property| form_type(property).is_none())
        .map(|property| rules_field(property))
        .collect();
    let together = (!fields.is_empty()).then(|| {
        quote! {
            #[derive(::laravel::validation::Validate)]
            #[allow(dead_code, non_camel_case_types, clippy::all)]
            struct #rules_struct {
                #(#fields)*
            }

            results.push(
                #lw::__private::validate(
                    self,
                    <#rules_struct as ::laravel::validation::Validate>::declared_rules(),
                )
                .await,
            );
        }
    });
    let forms = validated.iter().filter_map(|property| {
        let ty = form_type(property)?;
        let property_name = &property.name;
        Some(quote! {
            results.push(
                #lw::__private::validate_form(
                    self,
                    #property_name,
                    <#ty as ::laravel::validation::Validate>::declared_rules(),
                )
                .await,
            );
        })
    });

    // A property's own rules, alone, unless they name another field, which the rules' struct
    // then has to have: such a property is checked with the others' rules, and the caller
    // keeps its messages...
    let single = validated.iter().map(|property| {
        let (ident, property_name) = (property.ident, &property.name);
        if let Some(ty) = form_type(property) {
            return quote! {
                #property_name => #lw::__private::validate_form(
                    self,
                    #property_name,
                    <#ty as ::laravel::validation::Validate>::declared_rules(),
                ),
            };
        }
        if property.rules.iter().any(|rules| names_other_fields(rules)) {
            return quote!(#property_name => self.validate_properties(),);
        }
        let field = rules_field(property);
        let single_struct = format_ident!("__{}Rules_{}", name, ident);
        quote! {
            #property_name => {
                #[derive(::laravel::validation::Validate)]
                #[allow(dead_code, non_camel_case_types, clippy::all)]
                struct #single_struct {
                    #field
                }

                #lw::__private::validate(
                    self,
                    <#single_struct as ::laravel::validation::Validate>::declared_rules(),
                )
            }
        }
    });

    quote! {
        fn validate_properties(
            &self,
        ) -> #lw::__private::BoxFuture<'_, ::core::result::Result<(), ::laravel::validation::ValidationError>> {
            ::std::boxed::Box::pin(async move {
                let mut results = ::std::vec::Vec::new();
                #together
                #(#forms)*
                #lw::__private::merge_validation(results)
            })
        }

        fn validate_property(
            &self,
            name: &str,
        ) -> #lw::__private::BoxFuture<'_, ::core::result::Result<(), ::laravel::validation::ValidationError>> {
            match name {
                #(#single)*
                _ => ::std::boxed::Box::pin(::core::future::ready(::core::result::Result::Ok(()))),
            }
        }
    }
}

/// The struct of a form object: the type of a property marked with a bare `#[validate]` alone,
/// where that is a struct of the application's own and not an `Option`, a list, a map or a
/// wrapper. Livewire's form objects are never null; an `Option` of a struct, like a list, is
/// checked as part of the component, with messages that name the path, as Livewire's are for a
/// nullable object or an array.
fn form_type<'a>(property: &Property<'a>) -> Option<&'a Type> {
    if !property
        .rules
        .iter()
        .all(|attribute| matches!(attribute.meta, Meta::Path(_)))
    {
        return None;
    }
    let ty = property.ty;
    if option_or_vec_inner(ty).is_some() {
        return None;
    }
    let Type::Path(path) = ty else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    let last = path.path.segments.last()?;
    const NOT_FORMS: [&str; 17] = [
        "Vec",
        "VecDeque",
        "LinkedList",
        "HashSet",
        "BTreeSet",
        "IndexSet",
        "BinaryHeap",
        "HashMap",
        "BTreeMap",
        "IndexMap",
        "Box",
        "Arc",
        "Rc",
        "Cow",
        "Option",
        "Sometimes",
        "Value",
    ];
    if NOT_FORMS.iter().any(|name| last.ident == name) {
        return None;
    }
    Some(ty)
}

/// A property's field in a struct of rules: under the name the browser knows it by, so that
/// error messages are keyed by that name, and called by its Rust name's words in the messages
/// unless the rules give it a label.
fn rules_field(property: &Property<'_>) -> TokenStream {
    let (ident, ty, rules) = (property.ident, property.ty, &property.rules);
    if property.name == property.field {
        return quote!(#(#rules)* #ident: #ty,);
    }
    let name = &property.name;
    let labelled = rules.iter().any(|rules| mentions(rules, &["label"]));
    let label = (!labelled).then(|| {
        let label = words(&property.field);
        quote!(#[validate(label = #label)])
    });
    quote!(#[serde(rename = #name)] #label #(#rules)* #ident: #ty,)
}

/// The rules that name another field of the input, so that a property with them is checked
/// with the others' rules.
const CROSS_FIELD_RULES: &[&str] = &[
    "accepted_if",
    "after",
    "after_or_equal",
    "before",
    "before_or_equal",
    "date_equals",
    "declined_if",
    "different",
    "gt",
    "gte",
    "lt",
    "lte",
    "missing_if",
    "missing_unless",
    "missing_with",
    "missing_with_all",
    "present_if",
    "present_unless",
    "present_with",
    "present_with_all",
    "prohibited_if",
    "prohibited_if_accepted",
    "prohibited_if_declined",
    "prohibited_unless",
    "prohibits",
    "required_if",
    "required_if_accepted",
    "required_if_declined",
    "required_unless",
    "required_with",
    "required_with_all",
    "required_without",
    "required_without_all",
    "same",
];

/// Whether a `#[validate(..)]` attribute uses a rule that names another field.
fn names_other_fields(attribute: &Attribute) -> bool {
    mentions(attribute, CROSS_FIELD_RULES)
}

/// Whether an attribute's arguments hold one of `words` as an identifier.
fn mentions(attribute: &Attribute, words: &[&str]) -> bool {
    fn any(tokens: TokenStream, words: &[&str]) -> bool {
        tokens.into_iter().any(|token| match token {
            TokenTree::Ident(ident) => words.iter().any(|word| ident == word),
            TokenTree::Group(group) => any(group.stream(), words),
            _ => false,
        })
    }
    match &attribute.meta {
        Meta::List(list) => any(list.tokens.clone(), words),
        _ => false,
    }
}
