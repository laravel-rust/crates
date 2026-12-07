//! Procedural macros for [laravel-livewire](https://crates.io/crates/laravel-livewire).
//!
//! Use them through `laravel-livewire`, which re-exports them: `#[derive(Component)]` on a
//! component's struct declares its public properties, and `#[component]` on its `impl` block
//! declares its actions, listeners, computed properties and lifecycle hooks. The
//! `laravel-livewire` documentation describes both.

use proc_macro::TokenStream;

mod component;
mod derive;
mod util;

/// Declares a struct as the state of a Livewire component.
///
/// Every `pub` field is a public property: it travels to the browser in the component's
/// snapshot and the browser may update it, unless it is `#[locked]`. Fields that aren't `pub`
/// are private: they never leave the server and start from `Default` on every request.
/// `#[validate(..)]` takes Laravel Rust's validation rules. The struct must implement `Default`.
#[proc_macro_derive(Component, attributes(locked, validate))]
pub fn derive_component(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as syn::DeriveInput);

    derive::expand(&input)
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
/// `layout = "layouts.app"` and `title = "Create post"` for a full-page component.
#[proc_macro_attribute]
pub fn component(args: TokenStream, item: TokenStream) -> TokenStream {
    let item = syn::parse_macro_input!(item as syn::ItemImpl);

    component::expand(args.into(), item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
