//! `#[component]`: a component's actions, listeners, computed properties and hooks.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Attribute, ImplItem, ImplItemFn, ItemImpl, LitStr, Type};

use crate::util::{
    RenameAll, check_wire_name, is_request, krate, name_of, parameters, receiver, returns_result,
    returns_value,
};

/// What `#[component(pagination)]` lets the browser call, as Livewire's pagination links do.
const PAGINATION: &[&str] = &[
    "gotoPage",
    "nextPage",
    "previousPage",
    "setPage",
    "resetPage",
];

/// The lifecycle hooks found by name, with the values each one receives after `self`.
const HOOKS: &[(&str, &[&str])] = &[
    ("mount", &[]),
    ("boot", &[]),
    ("booted", &[]),
    ("hydrate", &[]),
    ("dehydrate", &[]),
    ("updating", &["path", "value"]),
    ("updated", &["path", "value"]),
    ("rendering", &[]),
    ("rendered", &["html"]),
    ("render", &[]),
    ("authorize", &["attempt"]),
    ("exception", &["error"]),
    ("title", &[]),
];

#[derive(Default)]
struct Options {
    name: Option<LitStr>,
    layout: Option<LitStr>,
    title: Option<LitStr>,
    rename_all: Option<LitStr>,
    /// `pagination`, and where it is written.
    pagination: Option<Span>,
}

#[derive(Default)]
struct Roles {
    action: bool,
    /// `#[action(name = "..")]`: what the browser calls the action.
    action_name: Option<LitStr>,
    listens: Vec<LitStr>,
    computed: bool,
    renderless: bool,
}

pub(crate) fn expand(args: TokenStream, mut item: ItemImpl) -> syn::Result<TokenStream> {
    let options = parse_options(args)?;
    if let Some((_, path, _)) = &item.trait_ {
        return Err(syn::Error::new_spanned(
            path,
            "`#[component]` goes on the component's own `impl` block, not on a trait implementation",
        ));
    }
    if !item.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &item.generics,
            "a Livewire component can't be generic",
        ));
    }
    let self_ty = item.self_ty.clone();
    let type_name = match &*self_ty {
        Type::Path(path) if path.qself.is_none() => path
            .path
            .segments
            .last()
            .map(|segment| name_of(&segment.ident))
            .ok_or_else(|| syn::Error::new_spanned(&self_ty, "expected the component's struct"))?,
        other => {
            return Err(syn::Error::new_spanned(
                other,
                "expected the component's struct",
            ));
        }
    };
    if let Some(name) = &options.name {
        check_name(name)?;
    }

    let rename_all = match &options.rename_all {
        Some(value) => RenameAll::parse(value)?,
        None => RenameAll::None,
    };

    let lw = krate();
    let mut actions: Vec<String> = Vec::new();
    let mut listeners = Vec::new();
    let mut renderless = Vec::new();
    // The methods the browser may run, each under the name it knows them by.
    let mut callables: Vec<(String, ImplItemFn)> = Vec::new();
    let mut computed = Vec::new();
    let mut hooks: Vec<ImplItemFn> = Vec::new();
    let mut property_hooks: Vec<(bool, String, ImplItemFn)> = Vec::new();
    let mut extra = Vec::new();

    for impl_item in &mut item.items {
        let ImplItem::Fn(method) = impl_item else {
            continue;
        };
        let roles = take_roles(&mut method.attrs)?;
        let name = name_of(&method.sig.ident);
        let is_hook = HOOKS.iter().any(|(hook, _)| *hook == name)
            || name.starts_with("updating_")
            || name.starts_with("updated_");

        if roles.action || !roles.listens.is_empty() || roles.computed || roles.renderless {
            if is_hook {
                return Err(syn::Error::new_spanned(
                    &method.sig.ident,
                    format!(
                        "`{name}` is a lifecycle hook, which the browser can never call: rename the method or remove its Livewire attributes"
                    ),
                ));
            }
            if receiver(&method.sig).is_none() {
                return Err(syn::Error::new_spanned(
                    &method.sig,
                    "Livewire methods take `&self` or `&mut self`",
                ));
            }
        }

        if roles.computed {
            if roles.action || !roles.listens.is_empty() || roles.renderless {
                return Err(syn::Error::new_spanned(
                    &method.sig.ident,
                    "a `#[computed]` property can't also be an action or a listener",
                ));
            }
            if receiver(&method.sig) == Some(true) {
                return Err(syn::Error::new_spanned(
                    &method.sig,
                    "a `#[computed]` property takes `&self`",
                ));
            }
            for (parameter, ty) in parameters(&method.sig)? {
                if !is_request(&ty) {
                    return Err(syn::Error::new_spanned(
                        ty,
                        format!(
                            "a `#[computed]` property takes no parameters other than a `&Request` (found `{parameter}`)"
                        ),
                    ));
                }
            }
            if !returns_value(&method.sig) {
                return Err(syn::Error::new_spanned(
                    &method.sig,
                    "a `#[computed]` property returns its value",
                ));
            }
            let template_name = rename_all.apply(&name);
            if computed
                .iter()
                .any(|(other, _): &(String, syn::Signature)| *other == template_name)
            {
                return Err(syn::Error::new_spanned(
                    &method.sig.ident,
                    format!("two computed properties would both be `{template_name}` in templates"),
                ));
            }
            let (original, accessor) = rewrite_computed(method, &template_name)?;
            extra.push(ImplItem::Fn(original));
            computed.push((template_name, accessor.sig.clone()));
            *method = accessor;
            continue;
        }

        if roles.renderless && !roles.action && roles.listens.is_empty() {
            return Err(syn::Error::new_spanned(
                &method.sig.ident,
                "`#[renderless]` goes on an `#[action]` or an `#[on(..)]` listener",
            ));
        }
        if roles.action || !roles.listens.is_empty() {
            for (parameter, ty) in parameters(&method.sig)? {
                if matches!(ty, Type::Reference(_)) && !is_request(&ty) {
                    return Err(syn::Error::new_spanned(
                        ty,
                        format!(
                            "the browser sends `{parameter}`, so take it as an owned type, such as `String` rather than `&str`"
                        ),
                    ));
                }
            }
            let wire_name = match &roles.action_name {
                Some(given) => check_wire_name(given)?,
                None => rename_all.apply(&name),
            };
            if callables.iter().any(|(other, _)| *other == wire_name)
                || (options.pagination.is_some() && PAGINATION.contains(&wire_name.as_str()))
            {
                return Err(syn::Error::new_spanned(
                    &method.sig.ident,
                    format!(
                        "two methods would both be `{wire_name}` to the browser: name one with `#[action(name = \"..\")]`"
                    ),
                ));
            }
            if roles.action {
                actions.push(wire_name.clone());
            }
            for event in &roles.listens {
                listeners.push((event.value(), wire_name.clone()));
            }
            if roles.renderless {
                renderless.push(wire_name.clone());
            }
            callables.push((wire_name, method.clone()));
            continue;
        }

        if is_hook {
            if receiver(&method.sig).is_none() {
                return Err(syn::Error::new_spanned(
                    &method.sig,
                    format!("the `{name}` hook takes `&self` or `&mut self`"),
                ));
            }
            if let Some(property) = name.strip_prefix("updating_") {
                property_hooks.push((false, property.to_owned(), method.clone()));
            } else if let Some(property) = name.strip_prefix("updated_") {
                property_hooks.push((true, property.to_owned(), method.clone()));
            } else {
                hooks.push(method.clone());
            }
        }
    }
    item.items.extend(extra);
    // `calls_action` takes a method by the browser's name or by its own. A name for the
    // browser that is another method's own would make it answer for both...
    for (wire_name, method) in &callables {
        let rust_name = name_of(&method.sig.ident);
        if options.pagination.is_some() && PAGINATION.contains(&rust_name.as_str()) {
            return Err(syn::Error::new_spanned(
                &method.sig.ident,
                format!(
                    "`{rust_name}` is what the browser calls to turn pages, which `pagination` answers: a check in `authorize` couldn't tell that call from this method. Give the method another name"
                ),
            ));
        }
        if *wire_name != rust_name
            && callables
                .iter()
                .any(|(_, other)| name_of(&other.sig.ident) == *wire_name)
        {
            return Err(syn::Error::new_spanned(
                &method.sig.ident,
                format!(
                    "`{wire_name}` is the browser's name of `{rust_name}` and the name of another method that the browser runs: a check in `authorize` couldn't tell the two apart. Give one of them another name"
                ),
            ));
        }
    }

    let hook = |name: &str| {
        hooks
            .iter()
            .find(|method| name_of(&method.sig.ident) == name)
    };
    // Held while the component's own code runs: when it ends, Livewire forgets the models the
    // request read, since the code may have changed them...
    let ran = quote!(let _ran = #lw::__private::component_code(););
    let mount_params: Vec<String> = match hook("mount") {
        Some(mount) => parameters(&mount.sig)?
            .into_iter()
            .filter(|(_, ty)| !is_request(ty))
            .map(|(name, _)| name)
            .collect(),
        None => Vec::new(),
    };

    let mut hook_arms = Vec::new();
    if let Some(mount) = hook("mount") {
        let call = invoke(mount, |position, name, ty| {
            Ok(
                quote!((&&&&#lw::__private::Kind::<#ty>::new()).read_arg(args, #position, #name).await?),
            )
        })?;
        hook_arms.push(quote!(#lw::Hook::Mount(args) => { #ran let _ = &args; #call; }));
    }
    for (hook_name, variant) in [
        ("boot", quote!(Boot)),
        ("booted", quote!(Booted)),
        ("hydrate", quote!(Hydrate)),
        ("dehydrate", quote!(Dehydrate)),
        ("rendering", quote!(Rendering)),
    ] {
        if let Some(method) = hook(hook_name) {
            let call = invoke(method, fixed(hook_name, &[]))?;
            hook_arms.push(quote!(#lw::Hook::#variant => { #ran #call; }));
        }
    }
    for (hook_name, variant) in [("updating", quote!(Updating)), ("updated", quote!(Updated))] {
        if let Some(method) = hook(hook_name) {
            let call = invoke(method, fixed(hook_name, &[quote!(path), quote!(value)]))?;
            hook_arms.push(
                quote!(#lw::Hook::#variant { path, value } => { #ran let _ = (&path, &value); #call; }),
            );
        }
    }
    if let Some(method) = hook("rendered") {
        let call = invoke(method, fixed("rendered", &[quote!(html)]))?;
        hook_arms.push(quote!(#lw::Hook::Rendered(html) => { #ran let _ = &html; #call; }));
    }
    if let Some(method) = hook("authorize") {
        let call = invoke(method, fixed("authorize", &[quote!(attempt)]))?;
        hook_arms.push(quote! {
            #lw::Hook::Authorize(attempt) => {
                #ran
                let _ = &attempt;
                let allowed = #call;
                return ::core::result::Result::Ok(#lw::HookOutcome::Allowed(#lw::__private::allowed(allowed)));
            }
        });
    }
    if let Some(method) = hook("exception") {
        let call = invoke(method, fixed("exception", &[quote!(error)]))?;
        hook_arms.push(quote! {
            #lw::Hook::Exception(error) => {
                #ran
                let _ = &error;
                let handled = #call;
                return ::core::result::Result::Ok(#lw::HookOutcome::Handled(#lw::__private::handled(handled)));
            }
        });
    }
    if let Some(method) = hook("title") {
        let call = invoke(method, fixed("title", &[]))?;
        hook_arms.push(quote! {
            #lw::Hook::Title => {
                #ran
                let title = #call;
                return ::core::result::Result::Ok(#lw::HookOutcome::Title(#lw::__private::title(title)));
            }
        });
    }
    for (updated, variant) in [
        (false, quote!(UpdatingProperty)),
        (true, quote!(UpdatedProperty)),
    ] {
        let arms = property_hooks
            .iter()
            .filter(|(is_updated, _, _)| *is_updated == updated)
            .map(|(_, property, method)| {
                let hook_name = name_of(&method.sig.ident);
                let field = format_ident!("{}", property, span = method.sig.ident.span());
                let call = invoke(method, fixed(&hook_name, &[quote!(value), quote!(key)]))?;
                // A hook for a field that doesn't exist fails to compile here...
                let check = quote_spanned!(method.sig.ident.span()=> let _ = |component: &Self| { let _ = &component.#field; };);
                Ok(quote!(#property => { #ran #check #call; }))
            })
            .collect::<syn::Result<Vec<_>>>()?;
        if !arms.is_empty() {
            hook_arms.push(quote! {
                #lw::Hook::#variant { property, value, key } => {
                    let _ = (&value, &key);
                    match property {
                        #(#arms)*
                        _ => {}
                    }
                }
            });
        }
    }

    let mut call_arms = callables
        .iter()
        .map(|(name, method)| {
            // An event's parameters come by name, spelled as the methods are...
            let call = invoke(method, |position, parameter, ty| {
                let parameter = rename_all.apply(parameter);
                Ok(quote!((&&&&#lw::__private::Kind::<#ty>::new()).read_arg(&args, #position, #parameter).await?))
            })?;
            Ok(quote!(#name => { #ran let value = #call; #lw::__private::returned(value) }))
        })
        .collect::<syn::Result<Vec<_>>>()?;
    if let Some(span) = options.pagination {
        // Livewire's own names, whatever `rename_all` says: its pagination links call them...
        actions.extend(PAGINATION.iter().map(|name| (*name).to_owned()));
        let turns = PAGINATION.iter();
        // A component without a `paginators` property is told so where it says `pagination`...
        let paginators = quote_spanned!(span=> &mut self.paginators);
        call_arms.push(quote! {
            #(#turns)|* => {
                #ran
                #lw::__private::paginate(#paginators, method, &args)?;
                ::core::result::Result::Ok(#lw::__private::Value::Null)
            }
        });
    }

    // What the browser sends as an argument travels as a model's key or as it is, and then it
    // has to be `Wireable`, as a property has to be. So does what `mount` is given: a template
    // may pass on what the page changed in the parent...
    let mut argument_checks = Vec::new();
    for method in callables
        .iter()
        .map(|(_, method)| method)
        .chain(hook("mount"))
    {
        for (_, ty) in parameters(&method.sig)? {
            if is_request(&ty) {
                continue;
            }
            argument_checks.push(quote_spanned! {ty.span()=>
                (&&&&#lw::__private::Kind::<#ty>::new()).travels().wireable();
            });
        }
    }

    let computed_entries = computed
        .iter()
        .map(|(name, sig)| {
            let ident = &sig.ident;
            let mut call_args = Vec::new();
            let mut needs_request = false;
            for (_, ty) in parameters(sig)? {
                if is_request(&ty) {
                    needs_request = true;
                    call_args.push(quote!(&__request));
                }
            }
            let request = needs_request.then(|| quote!(let __request = #lw::__private::request()?;));
            let mut call = quote!(Self::#ident(self, #(#call_args),*));
            if sig.asyncness.is_some() {
                call = quote!(#call.await);
            }
            if returns_result(sig) {
                call = quote!(#call?);
            }
            Ok(quote! {
                {
                    #ran
                    #request
                    let value = #call;
                    data.insert(::std::string::String::from(#name), #lw::__private::to_template(&value)?);
                }
            })
        })
        .collect::<syn::Result<Vec<_>>>()?;

    let render = match hook("render") {
        Some(method) => {
            let call = invoke(method, fixed("render", &[]))?;
            quote!({ #ran ::core::result::Result::Ok(#lw::__private::rendered_view(#call)) })
        }
        None => quote!(::core::result::Result::Ok(::core::option::Option::None)),
    };

    // Names for the browser or the template that aren't the methods' own, each with the
    // method's: Rust code may ask by either. What the browser runs and what templates read are
    // two lists, so that a name is looked up among its own kind...
    let renamed: Vec<TokenStream> = callables
        .iter()
        .map(|(name, method)| (name, name_of(&method.sig.ident)))
        .filter(|(name, method)| *name != method)
        .map(|(name, method)| quote!((#name, #method)))
        .collect();
    let renamed_computed: Vec<TokenStream> = computed
        .iter()
        .map(|(name, sig)| (name, name_of(&sig.ident)))
        .filter(|(name, method)| *name != method)
        .map(|(name, method)| quote!((#name, #method)))
        .collect();

    let explicit_name = option_str(options.name.as_ref());
    let layout = option_str(options.layout.as_ref());
    let title = option_str(options.title.as_ref());
    let computed_names: Vec<&String> = computed.iter().map(|(name, _)| name).collect();
    let events = listeners.iter().map(|(event, _)| event);
    let listener_methods = listeners.iter().map(|(_, method)| method);

    Ok(quote! {
        #item

        const _: () = {
            #[allow(unused_imports)]
            use #lw::__private::{
                ModelKind as _, ModelListKind as _, OptionalModelKind as _, PlainKind as _,
                TravelsModel as _, TravelsPlain as _,
            };

            // First, so that an argument which can't travel says so before anything else...
            #[allow(dead_code)]
            fn __livewire_arguments_travel() {
                #(#argument_checks)*
            }

            #[automatically_derived]
            impl #lw::Component for #self_ty {
                fn name() -> &'static str {
                    static NAME: ::std::sync::OnceLock<::std::string::String> = ::std::sync::OnceLock::new();
                    NAME.get_or_init(|| #lw::__private::component_name(#explicit_name, ::core::module_path!(), #type_name))
                }

                fn info() -> &'static #lw::ComponentInfo {
                    static INFO: #lw::ComponentInfo = #lw::ComponentInfo::__new(
                        &[#(#actions),*],
                        &[#((#events, #listener_methods)),*],
                        &[#(#renderless),*],
                        &[#(#computed_names),*],
                        &[#(#mount_params),*],
                        #layout,
                        #title,
                    );
                    &INFO
                }

                #[allow(unused_variables, unreachable_code, clippy::let_unit_value, clippy::unit_arg)]
                fn hook<'a>(
                    &'a mut self,
                    hook: #lw::Hook<'a>,
                ) -> #lw::__private::BoxFuture<'a, ::laravel::Result<#lw::HookOutcome>> {
                    ::std::boxed::Box::pin(async move {
                        match hook {
                            #(#hook_arms)*
                            _ => {}
                        }
                        ::core::result::Result::Ok(#lw::HookOutcome::Done)
                    })
                }

                #[allow(unused_variables, unreachable_code, clippy::let_unit_value, clippy::unit_arg)]
                fn call<'a>(
                    &'a mut self,
                    method: &'a str,
                    args: #lw::Args<'a>,
                ) -> #lw::__private::BoxFuture<'a, ::laravel::Result<#lw::__private::Value>> {
                    ::std::boxed::Box::pin(async move {
                        match method {
                            #(#call_arms)*
                            _ => ::core::result::Result::Err(#lw::__private::not_callable(method)),
                        }
                    })
                }

                #[allow(unused_mut)]
                fn computed<'a>(
                    &'a self,
                ) -> #lw::__private::BoxFuture<'a, ::laravel::Result<#lw::__private::Map>> {
                    ::std::boxed::Box::pin(async move {
                        let mut data = #lw::__private::Map::new();
                        #(#computed_entries)*
                        ::core::result::Result::Ok(data)
                    })
                }

                #[allow(clippy::let_unit_value)]
                fn render<'a>(
                    &'a mut self,
                ) -> #lw::__private::BoxFuture<'a, ::laravel::Result<::core::option::Option<::laravel::view::View>>> {
                    ::std::boxed::Box::pin(async move { #render })
                }

                fn __methods() -> &'static [(&'static str, &'static str)] {
                    const METHODS: &[(&str, &str)] = &[#(#renamed),*];
                    METHODS
                }

                fn __computed() -> &'static [(&'static str, &'static str)] {
                    const COMPUTED: &[(&str, &str)] = &[#(#renamed_computed),*];
                    COMPUTED
                }
            }

        };

        #lw::__private::inventory::submit! {
            #lw::__private::Registration::of::<#self_ty>()
        }
    })
}

fn parse_options(args: TokenStream) -> syn::Result<Options> {
    let mut options = Options::default();
    let parser = syn::meta::parser(|meta| {
        let slot = if meta.path.is_ident("name") {
            &mut options.name
        } else if meta.path.is_ident("layout") {
            &mut options.layout
        } else if meta.path.is_ident("title") {
            &mut options.title
        } else if meta.path.is_ident("rename_all") {
            &mut options.rename_all
        } else if meta.path.is_ident("pagination") {
            options.pagination = Some(meta.path.span());
            return Ok(());
        } else {
            return Err(
                meta.error("expected `name`, `layout`, `title`, `rename_all` or `pagination`")
            );
        };
        *slot = Some(meta.value()?.parse()?);
        Ok(())
    });
    syn::parse::Parser::parse2(parser, args)?;
    Ok(options)
}

fn check_name(name: &LitStr) -> syn::Result<()> {
    let value = name.value();
    let valid = !value.is_empty()
        && value.split('.').all(|segment| {
            !segment.is_empty()
                && segment.chars().all(|character| {
                    character.is_ascii_lowercase()
                        || character.is_ascii_digit()
                        || character == '-'
                        || character == '_'
                })
        });
    if valid {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            name,
            "a component name is lowercase words with dashes, separated by dots, such as `posts.create-post`",
        ))
    }
}

fn option_str(value: Option<&LitStr>) -> TokenStream {
    match value {
        Some(value) => quote!(::core::option::Option::Some(#value)),
        None => quote!(::core::option::Option::None),
    }
}

/// Removes `#[action]`, `#[on(..)]`, `#[computed]` and `#[renderless]` from a method.
fn take_roles(attrs: &mut Vec<Attribute>) -> syn::Result<Roles> {
    let mut roles = Roles::default();
    let mut kept = Vec::with_capacity(attrs.len());
    for attribute in attrs.drain(..) {
        let path = attribute.path();
        if path.is_ident("action") && !matches!(attribute.meta, syn::Meta::Path(_)) {
            attribute.parse_nested_meta(|meta| {
                if meta.path.is_ident("name") {
                    roles.action_name = Some(meta.value()?.parse()?);
                    Ok(())
                } else {
                    Err(meta.error("expected `name = \"..\"`"))
                }
            })?;
            roles.action = true;
        } else if path.is_ident("action")
            || path.is_ident("computed")
            || path.is_ident("renderless")
        {
            if !matches!(attribute.meta, syn::Meta::Path(_)) {
                return Err(syn::Error::new_spanned(
                    &attribute,
                    "this attribute takes no arguments",
                ));
            }
            if path.is_ident("action") {
                roles.action = true;
            } else if path.is_ident("computed") {
                roles.computed = true;
            } else {
                roles.renderless = true;
            }
        } else if path.is_ident("on") {
            let events = attribute.parse_args_with(
                syn::punctuated::Punctuated::<LitStr, syn::Token![,]>::parse_terminated,
            )?;
            if events.is_empty() {
                return Err(syn::Error::new_spanned(
                    &attribute,
                    "name the event: `#[on(\"post-created\")]`",
                ));
            }
            for event in events {
                if event.value().is_empty() {
                    return Err(syn::Error::new_spanned(
                        event,
                        "an event name can't be empty",
                    ));
                }
                roles.listens.push(event);
            }
        } else {
            kept.push(attribute);
        }
    }
    *attrs = kept;
    Ok(roles)
}

/// The arguments of a hook that receives fixed values, such as `updating(path, value)`.
fn fixed<'a>(
    hook: &'a str,
    values: &'a [TokenStream],
) -> impl Fn(usize, &str, &Type) -> syn::Result<TokenStream> + 'a {
    move |position, _, ty| {
        values.get(position).cloned().ok_or_else(|| {
            syn::Error::new_spanned(
                ty,
                if values.is_empty() {
                    format!("the `{hook}` hook takes no parameters other than a `&Request`")
                } else {
                    format!("the `{hook}` hook takes at most {} parameters after `self`, besides a `&Request`", values.len())
                },
            )
        })
    }
}

/// A call of `method`, awaited when it is `async`, with `?` when it returns a `Result`. A
/// `&Request` parameter gets the current request; `argument` builds every other one from its
/// position among them, its name and its type.
fn invoke(
    method: &ImplItemFn,
    argument: impl Fn(usize, &str, &Type) -> syn::Result<TokenStream>,
) -> syn::Result<TokenStream> {
    let lw = krate();
    let ident = &method.sig.ident;
    let mut bindings = Vec::new();
    let mut call_args = Vec::new();
    let mut needs_request = false;
    let mut position = 0;
    for (index, (name, ty)) in parameters(&method.sig)?.into_iter().enumerate() {
        if is_request(&ty) {
            needs_request = true;
            call_args.push(quote!(&__request));
            continue;
        }
        let local = format_ident!("__argument_{}", index, span = Span::call_site());
        let value = argument(position, &name, &ty)?;
        bindings.push(quote_spanned!(ty.span()=> let #local: #ty = #value;));
        call_args.push(quote!(#local));
        position += 1;
    }
    let request = needs_request.then(|| quote!(let __request = #lw::__private::request()?;));
    // A path call, so that an inherent method wins over the trait's method of the same name...
    let mut call = quote!(Self::#ident(self, #(#call_args),*));
    if method.sig.asyncness.is_some() {
        call = quote!(#call.await);
    }
    if returns_result(&method.sig) {
        call = quote!(#call?);
    }
    Ok(quote!({
        #request
        #(#bindings)*
        #call
    }))
}

/// Splits a `#[computed]` method into the original, renamed, and an accessor with the original
/// name that remembers the value for the rest of the request.
fn rewrite_computed(method: &ImplItemFn, name: &str) -> syn::Result<(ImplItemFn, ImplItemFn)> {
    let lw = krate();
    let mut original = method.clone();
    original.sig.ident = format_ident!("__livewire_computed_{}", name_of(&method.sig.ident));
    original.vis = syn::Visibility::Inherited;
    original
        .attrs
        .retain(|attribute| !attribute.path().is_ident("doc"));
    original.attrs.push(syn::parse_quote!(#[doc(hidden)]));

    let original_ident = &original.sig.ident;
    let call_args = parameters(&method.sig)?
        .into_iter()
        .map(|(parameter, _)| format_ident!("{}", parameter))
        .collect::<Vec<_>>();
    let call = quote!(Self::#original_ident(self, #(#call_args),*));
    let body = match (method.sig.asyncness.is_some(), returns_result(&method.sig)) {
        (false, false) => quote!(#lw::__private::computed_value(#name, || #call)),
        (false, true) => quote!(#lw::__private::computed_result(#name, || #call)),
        (true, false) => quote!(#lw::__private::computed_value_async(#name, #call).await),
        (true, true) => quote!(#lw::__private::computed_result_async(#name, #call).await),
    };

    let mut accessor = method.clone();
    accessor.block = syn::parse_quote!({ #body });
    Ok((original, accessor))
}
