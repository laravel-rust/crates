//! Procedural macros for [laravel-livewire](https://crates.io/crates/laravel-livewire).
//!
//! Use them through `laravel-livewire`, which re-exports them: `#[derive(Component)]` on a
//! component's struct declares its public properties, `#[component]` on its `impl` block
//! declares its actions, listeners, computed properties and lifecycle hooks, and
//! `#[derive(Wireable)]` lets a struct or an enum of your own travel in a component's state.
//! The `laravel-livewire` documentation describes them.

use proc_macro::TokenStream;

mod component;
mod derive;
mod util;
mod wireable;

/// Declares a struct as the state of a Livewire component.
///
/// Every `pub` field is a public property: it travels to the browser in the component's
/// snapshot and the browser may update it, unless it is `#[locked]`. Fields that aren't `pub`
/// are private: they never leave the server and start from `Default` on every request.
/// `#[validate(..)]` takes Laravel Rust's validation rules. The struct must implement `Default`.
///
/// A property is a model (which travels as its route key), an `Option` or a `Vec` of one, or a
/// type that is `Wireable`. `#[wireable(unchecked)]` takes a property's type as it is, for a
/// type from another crate that holds no model.
///
/// `#[url]` keeps a property in the page's query string, with `as = ".."`, `history`, `keep`
/// and `except = ..`. `#[livewire(rename_all = "camelCase")]` on the struct spells the
/// properties' names for the browser, and `#[livewire(name = "..")]` on a field names one. A
/// name for the browser can't be the name of another property's field, since Rust code names
/// a property either way.
#[proc_macro_derive(Component, attributes(locked, validate, wireable, url, livewire))]
pub fn derive_component(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as syn::DeriveInput);

    derive::expand(&input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Lets a struct or an enum travel in a component's state: as a public property, inside one,
/// or as an argument of `mount`, an action or a listener.
///
/// Every field's type must be `Wireable` too, as serde's derives need every field to be
/// `Serialize`. A model never is, so the derive fails for a type that holds one: keep it as a
/// `ModelKey` there. `#[wireable(unchecked)]` on a field takes its type as it is, for a type
/// from another crate that holds no model. A field with `#[serde(skip)]` doesn't travel, so it
/// isn't checked.
#[proc_macro_derive(Wireable, attributes(wireable))]
pub fn derive_wireable(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as syn::DeriveInput);

    wireable::expand(&input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Declares the methods of a Livewire component: `#[action]` methods the browser may call,
/// `#[on("event")]` listeners, `#[computed]` properties, `#[renderless]` actions, and the
/// lifecycle hooks, found by name (`mount`, `boot`, `booted`, `hydrate`, `dehydrate`,
/// `updating`, `updated`, `updating_<property>`, `updated_<property>`, `rendering`, `rendered`,
/// `render`, `authorize`, `exception` and `title`).
///
/// Takes optional arguments: `name = "posts.create-post"` to name the component yourself,
/// `layout = "layouts.app"` and `title = "Create post"` for a full-page component,
/// `rename_all = "camelCase"` to spell the methods' names for the browser, and `pagination` to
/// let the page turn the pages of the component's `paginators`, a property that is a
/// `Paginators` itself. `#[action(name = "..")]` names one action for the browser, which can't
/// be the name of another method that the browser runs.
#[proc_macro_attribute]
pub fn component(args: TokenStream, item: TokenStream) -> TokenStream {
    let item = syn::parse_macro_input!(item as syn::ItemImpl);

    component::expand(args.into(), item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
