//! What a component is: the traits `#[derive(Component)]` and `#[component]` implement, and the
//! methods every component gets.
//!
//! What the macros refuse about the names a component has for the browser, as tests. Two
//! properties under one name:
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! #[livewire(rename_all = "camelCase")]
//! pub struct Table {
//!     pub table_search: String,
//!     #[livewire(name = "tableSearch")]
//!     pub search: String,
//! }
//!
//! #[component]
//! impl Table {}
//! ```
//!
//! Two methods under one name:
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Table {}
//!
//! #[component(rename_all = "camelCase")]
//! impl Table {
//!     #[action]
//!     fn mount_action(&mut self) {}
//!
//!     #[action(name = "mountAction")]
//!     fn mount_another(&mut self) {}
//! }
//! ```
//!
//! A name for the browser that is another property's field in Rust, or another method's name.
//! Rust code names a property or a method either way, so such a name would mean both, and a
//! check in `authorize` would answer for the wrong one:
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Editor {
//!     #[livewire(name = "data")]
//!     pub form_data: String,
//!     #[livewire(name = "oldData")]
//!     pub data: String,
//! }
//!
//! #[component]
//! impl Editor {}
//! ```
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Editor {}
//!
//! #[component]
//! impl Editor {
//!     #[action(name = "publish")]
//!     fn save(&mut self) {}
//!
//!     #[action(name = "release")]
//!     fn publish(&mut self) {}
//! }
//! ```
//!
//! A method under a name that `pagination` gives the browser:
//!
//! ```compile_fail
//! use laravel_livewire::Paginators;
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Posts {
//!     pub paginators: Paginators,
//! }
//!
//! #[component(pagination)]
//! impl Posts {
//!     #[action(name = "gotoPage")]
//!     fn jump(&mut self) {}
//! }
//! ```
//!
//! A method that has such a name in Rust, and another for the browser:
//!
//! ```compile_fail
//! use laravel_livewire::Paginators;
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Posts {
//!     pub paginators: Paginators,
//! }
//!
//! #[component(pagination)]
//! impl Posts {
//!     #[action(name = "jump")]
//!     #[allow(non_snake_case)]
//!     fn gotoPage(&mut self) {}
//! }
//! ```
//!
//! `pagination` without a `paginators` property:
//!
//! ```compile_fail,E0609
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Posts {}
//!
//! #[component(pagination)]
//! impl Posts {}
//! ```
//!
//! `pagination` with a `paginators` that holds a `Paginators` and isn't one: the page could add
//! paginators of its own to it, which it can't with the property itself:
//!
//! ```compile_fail,E0277
//! use laravel_livewire::Paginators;
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Posts {
//!     pub paginators: Box<Paginators>,
//! }
//!
//! #[component(pagination)]
//! impl Posts {}
//! ```
//!
//! A name that would be a path, and one that Livewire's own calls start with:
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Signup {
//!     #[livewire(name = "form.email")]
//!     pub email: String,
//! }
//!
//! #[component]
//! impl Signup {}
//! ```
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Signup {}
//!
//! #[component]
//! impl Signup {
//!     #[action(name = "__dispatch")]
//!     fn send(&mut self) {}
//! }
//! ```
//!
//! A spelling that isn't offered:
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! #[livewire(rename_all = "kebab-case")]
//! pub struct Signup {
//!     pub email_address: String,
//! }
//!
//! #[component]
//! impl Signup {}
//! ```
//!
//! And what they refuse about `#[url]`. A model, which a query string would let the page choose:
//!
//! ```compile_fail,E0308
//! # use laravel::model::model;
//! # #[model] pub struct Note { pub id: i64, pub title: String }
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct ShowNote {
//!     #[url]
//!     pub note: Option<Note>,
//! }
//!
//! #[component]
//! impl ShowNote {}
//! ```
//!
//! Two properties under one name of the query string:
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Search {
//!     #[url(as = "q")]
//!     pub query: String,
//!     #[url]
//!     pub q: String,
//! }
//!
//! #[component]
//! impl Search {}
//! ```
//!
//! A name that a query string can't have, an option that doesn't exist, and a field that isn't a
//! property:
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Search {
//!     #[url(as = "search term")]
//!     pub query: String,
//! }
//!
//! #[component]
//! impl Search {}
//! ```
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Search {
//!     #[url(sometimes)]
//!     pub query: String,
//! }
//!
//! #[component]
//! impl Search {}
//! ```
//!
//! ```compile_fail
//! use laravel_livewire::prelude::*;
//!
//! #[derive(Default, Component)]
//! pub struct Search {
//!     #[url]
//!     query: String,
//! }
//!
//! #[component]
//! impl Search {}
//! ```

use std::fmt;
use std::sync::Arc;

use laravel::session::Session;
use laravel::validation::ValidationError;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::BoxFuture;
use crate::errors::ErrorBag;
use crate::frame::{Dispatched, Frame, Scope};
use crate::value::LenientError;

/// A public property, as [`Properties::properties`] lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertyInfo {
    /// The property's name, as the browser, templates and error messages know it: the field's,
    /// unless `#[livewire(rename_all = "camelCase")]` or `#[livewire(name = "..")]` says
    /// otherwise.
    pub name: &'static str,
    /// Whether the browser may not change it (`#[locked]`).
    pub locked: bool,
    /// Whether it has validation rules (`#[validate(..)]`), which then run each time the browser
    /// changes it.
    pub validated: bool,
}

impl PropertyInfo {
    /// Describes a property.
    #[must_use]
    pub const fn new(name: &'static str, locked: bool, validated: bool) -> Self {
        Self {
            name,
            locked,
            validated,
        }
    }
}

/// A `#[url]` property, as [`Properties::url_properties`] lists it: a property that the page's
/// query string holds, and that takes its first value from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct UrlProperty {
    /// The property's name, as the browser knows it.
    pub name: &'static str,
    /// The name in the query string, from `as = ".."`, when it isn't the property's.
    pub alias: Option<&'static str>,
    /// Whether each change adds an entry to the browser's history, so that the back button
    /// undoes it (`history`). `None` leaves it to the property's type: a change of page does,
    /// other changes replace the current entry.
    pub history: Option<bool>,
    /// Whether the query string holds the value even when it is the one the page started with
    /// (`keep`).
    pub keep: bool,
    /// The value that stays out of the query string (`except = ..`), as JSON.
    pub except: Option<&'static str>,
}

impl UrlProperty {
    #[doc(hidden)]
    #[must_use]
    pub const fn __new(
        name: &'static str,
        alias: Option<&'static str>,
        history: Option<bool>,
        keep: bool,
        except: Option<&'static str>,
    ) -> Self {
        Self {
            name,
            alias,
            history,
            keep,
            except,
        }
    }
}

/// One name of the query string, and the property, or the path inside one, that it holds: what
/// [`Properties::url_bindings`] lists, and what livewire.js gets to keep the two in step.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct UrlBinding {
    /// The property, or a path inside it, such as `paginators.page`.
    pub path: String,
    /// The name in the query string.
    pub alias: String,
    /// Whether a change adds an entry to the browser's history.
    pub history: bool,
    /// Whether the query string holds the value even when it is the one the page started with.
    pub keep: bool,
    /// The value that stays out of the query string.
    pub except: Option<Value>,
}

impl UrlBinding {
    /// A binding of `path` to the query string's `alias`, which replaces the current history
    /// entry and leaves the first value out of the query string.
    #[must_use]
    pub fn new(path: impl Into<String>, alias: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            alias: alias.into(),
            history: false,
            keep: false,
            except: None,
        }
    }

    /// The binding of a whole property, as its `#[url]` attribute describes it.
    #[must_use]
    pub fn of(property: &UrlProperty) -> Self {
        Self {
            path: property.name.to_owned(),
            alias: property.alias.unwrap_or(property.name).to_owned(),
            history: property.history.unwrap_or(false),
            keep: property.keep,
            except: property
                .except
                .and_then(|except| serde_json::from_str(except).ok()),
        }
    }

    /// The same binding, with or without an entry in the browser's history for each change.
    #[must_use]
    pub const fn history(mut self, history: bool) -> Self {
        self.history = history;
        self
    }

    /// The same binding, kept in the query string or not while the value is the first one.
    #[must_use]
    pub const fn keep(mut self, keep: bool) -> Self {
        self.keep = keep;
        self
    }
}

/// A component's public properties, implemented by `#[derive(Component)]`.
///
/// Every `pub` field is a public property: its value travels to the browser in the component's
/// snapshot, comes back with each request, and the browser may change it unless it is
/// `#[locked]`. A property whose type is a model (a type with `#[model]`, or any type that
/// implements both `RouteModel` and `RouteParam`), an `Option` of one or a `Vec` of them, travels
/// as its route key only, and is found again on every request. Every other property travels as
/// it is, so its type is [`Wireable`](crate::Wireable), which no model is.
pub trait Properties: Default + Send + Sync + 'static {
    /// The public properties.
    fn properties() -> &'static [PropertyInfo];

    /// Whether the property `name` holds models.
    fn is_model_property(&self, name: &str) -> bool;

    /// The properties as the snapshot stores them.
    ///
    /// # Errors
    ///
    /// Fails when a property can't be serialized.
    fn dehydrate_properties(&self) -> laravel::Result<Map<String, Value>>;

    /// The properties as the component's template sees them.
    ///
    /// # Errors
    ///
    /// Fails when a property can't be serialized.
    fn template_properties(&self) -> laravel::Result<Map<String, Value>>;

    /// Sets the properties from a snapshot's data, finding models again.
    fn hydrate_properties<'a>(
        &'a mut self,
        data: &'a Map<String, Value>,
    ) -> BoxFuture<'a, laravel::Result<()>>;

    /// A property's value as a plain value, or `None` when there's no such property.
    fn get_property(&self, name: &str) -> Option<laravel::Result<Value>>;

    /// Sets a property from a plain value, read the way forms mean it.
    fn set_property<'a>(
        &'a mut self,
        name: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), InputError>>;

    /// Sets a property back to its value in `Default::default()`. Returns `false` when there's no
    /// such property.
    fn reset_property(&mut self, name: &str) -> bool;

    /// Checks the properties' `#[validate(..)]` rules.
    fn validate_properties(&self) -> BoxFuture<'_, Result<(), ValidationError>>;

    /// Checks the `#[validate(..)]` rules of the property `name` alone. The rules see every
    /// property's value, so `same(..)`, `required_with(..)` and custom rules that read another
    /// field find it. A form object, a struct marked with a bare `#[validate]`, is checked with
    /// its own rules against its own value, as Livewire checks one.
    fn validate_property(&self, name: &str) -> BoxFuture<'_, Result<(), ValidationError>>;

    /// The `#[url]` properties.
    #[must_use]
    fn url_properties() -> &'static [UrlProperty] {
        &[]
    }

    /// What the query string holds of the component as it is now: one binding for each `#[url]`
    /// property, and one for each page of a `#[url]` [`Paginators`](crate::Paginators).
    fn url_bindings(&self) -> Vec<UrlBinding> {
        Vec::new()
    }

    /// The properties' names, each with its field's name in Rust.
    #[doc(hidden)]
    #[must_use]
    fn __fields() -> &'static [(&'static str, &'static str)] {
        &[]
    }
}

/// The name the browser knows a property by, for a name that Rust code gave: the name itself,
/// or the property's own when `name` is its field's name in Rust.
pub(crate) fn wire_name<'a>(
    fields: &'static [(&'static str, &'static str)],
    name: &'a str,
) -> &'a str {
    if fields.iter().any(|(wire, _)| *wire == name) {
        return name;
    }
    fields
        .iter()
        .find(|(_, field)| *field == name)
        .map_or(name, |(wire, _)| *wire)
}

/// A path such as `form.email` with its property named as the browser knows it.
pub(crate) fn wire_path<'a>(
    fields: &'static [(&'static str, &'static str)],
    path: &'a str,
) -> std::borrow::Cow<'a, str> {
    let (root, rest) = match path.split_once('.') {
        Some((root, rest)) => (root, Some(rest)),
        None => (path, None),
    };
    let wire = wire_name(fields, root);
    if wire == root {
        return std::borrow::Cow::Borrowed(path);
    }
    std::borrow::Cow::Owned(match rest {
        Some(rest) => format!("{wire}.{rest}"),
        None => wire.to_owned(),
    })
}

/// Why a value couldn't be set on a property.
#[derive(Debug)]
#[non_exhaustive]
pub enum InputError {
    /// There's no public property of that name.
    Unknown(String),
    /// The value doesn't fit the property's type.
    Invalid(InvalidValue),
    /// Setting it failed, such as when a model couldn't be found.
    Failed(laravel::Error),
}

impl InputError {
    #[doc(hidden)]
    #[must_use]
    pub fn unknown(name: &str) -> Self {
        Self::Unknown(name.to_owned())
    }
}

/// A value that doesn't fit the type of the property it was meant for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidValue(LenientError);

impl InvalidValue {
    /// The message for the error bag, in Laravel's words, such as "The age field must be an
    /// integer.".
    #[must_use]
    pub fn message(&self, field: &str) -> String {
        self.0.field_message(field)
    }
}

impl fmt::Display for InvalidValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl InvalidValue {
    pub(crate) const fn new(error: LenientError) -> Self {
        Self(error)
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(f, "there's no public property `{name}`"),
            Self::Invalid(value) => value.fmt(f),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for InputError {}

impl From<laravel::Error> for InputError {
    fn from(error: laravel::Error) -> Self {
        Self::Failed(error)
    }
}

/// What a component's methods, listeners and lifecycle hooks are, as `#[component]` records them.
#[derive(Debug)]
pub struct ComponentInfo {
    /// The `#[action]` methods, which the browser may call.
    pub actions: &'static [&'static str],
    /// The events of `#[on(..)]` listeners, each with its method.
    pub listeners: &'static [(&'static str, &'static str)],
    /// The `#[renderless]` methods.
    pub renderless: &'static [&'static str],
    /// The `#[computed]` properties.
    pub computed: &'static [&'static str],
    /// The names of `mount`'s parameters.
    pub mount_parameters: &'static [&'static str],
    /// The layout a full-page component renders in, from `#[component(layout = "..")]`.
    pub layout: Option<&'static str>,
    /// The page title, from `#[component(title = "..")]`.
    pub title: Option<&'static str>,
}

impl ComponentInfo {
    #[doc(hidden)]
    #[must_use]
    pub const fn __new(
        actions: &'static [&'static str],
        listeners: &'static [(&'static str, &'static str)],
        renderless: &'static [&'static str],
        computed: &'static [&'static str],
        mount_parameters: &'static [&'static str],
        layout: Option<&'static str>,
        title: Option<&'static str>,
    ) -> Self {
        Self {
            actions,
            listeners,
            renderless,
            computed,
            mount_parameters,
            layout,
            title,
        }
    }

    /// The method that listens to `event`.
    #[must_use]
    pub fn listener(&self, event: &str) -> Option<&'static str> {
        self.listeners
            .iter()
            .find(|(name, _)| *name == event)
            .map(|(_, method)| *method)
    }

    /// The methods that listen to `event`, in the order they are declared.
    pub fn listeners_of<'a>(&'a self, event: &'a str) -> impl Iterator<Item = &'static str> + 'a {
        self.listeners
            .iter()
            .filter(move |(name, _)| *name == event)
            .map(|(_, method)| *method)
    }

    /// The events the component listens to.
    pub fn events(&self) -> impl Iterator<Item = &'static str> + '_ {
        let mut seen = Vec::new();
        self.listeners.iter().filter_map(move |(event, _)| {
            if seen.contains(event) {
                None
            } else {
                seen.push(*event);
                Some(*event)
            }
        })
    }
}

/// The arguments of a call: a list from the browser, or names from a template or an event.
#[derive(Debug, Clone, Copy)]
pub enum Args<'a> {
    /// Arguments by position, as `wire:click="save(1, 'draft')"` sends them.
    Positional(&'a [Value]),
    /// Arguments by name, as `livewire("name", post=1)` and events with an object send them.
    Named(&'a Map<String, Value>),
}

impl<'a> Args<'a> {
    /// The argument at `position`, or named `name`.
    #[must_use]
    pub fn get(&self, position: usize, name: &str) -> Option<&'a Value> {
        match self {
            Self::Positional(values) => values.get(position),
            Self::Named(values) => values.get(name),
        }
    }
}

/// What the browser asks of a component, for its `authorize` hook.
///
/// The paths, methods and events are named as the browser names them. For a component with
/// names of its own for the browser, such as `rename_all = "camelCase"`,
/// [`updates_property`](Self::updates_property) and [`calls_action`](Self::calls_action) also
/// take the names of the fields and methods in Rust, so a check written with either name holds.
///
/// While a component mounts, the browser asks one thing: the page's address gives the
/// `#[url]` properties their first values. [`updates`](Self::updates) lists those, as it lists
/// the changes of an update, so a rule about who may change a property holds for the value
/// that a link brings as well.
#[derive(Debug, Clone, Default)]
pub struct Attempt {
    pub(crate) mounting: bool,
    pub(crate) updates: Vec<String>,
    pub(crate) calls: Vec<String>,
    pub(crate) events: Vec<String>,
    /// The paths of `updates` whose property has another name in Rust, under that name.
    pub(crate) field_updates: Vec<String>,
    /// The methods of `calls` that have another name in Rust, under that name.
    pub(crate) methods: Vec<String>,
    /// The paths of `updates` and `field_updates` that take an item out of a list, which moves
    /// every item after it one place up.
    pub(crate) removals: Vec<String>,
}

impl Attempt {
    /// Whether the component is being mounted, rather than updated by the browser.
    #[must_use]
    pub const fn is_mounting(&self) -> bool {
        self.mounting
    }

    /// The property paths the browser changes, such as `form.email`.
    ///
    /// While the component mounts, these are the `#[url]` properties that the query string
    /// gave a value, each as a path: `filters.status` for `?filters[status]=open`, and
    /// `paginators.page` for `?page=2`. A value that didn't fit its property, or that the
    /// server's own parameter overruled, changed nothing and isn't listed. What the component's
    /// own code reads from the request isn't listed either, such as the page that
    /// [`Paginators::page`](crate::Paginators::page) takes from the address in `mount`: the
    /// hook sees that in the component's state.
    #[must_use]
    pub fn updates(&self) -> &[String] {
        &self.updates
    }

    /// The methods the request runs: the actions the browser calls, and the methods that listen
    /// to the events it sends.
    #[must_use]
    pub fn calls(&self) -> &[String] {
        &self.calls
    }

    /// The events the browser sends to the component's listeners.
    #[must_use]
    pub fn events(&self) -> &[String] {
        &self.events
    }

    /// Whether the browser changes `property`, anything inside it, or a value around it: for
    /// `form.email`, a change of `form.email`, of `form.email.domain`, and of `form` as a whole,
    /// which brings a new `email` along. An item that leaves a list moves the ones after it, so
    /// for `members.2.role` it is also a change when the browser removes `members.0`.
    ///
    /// `property` is the name the browser knows, or the field's name in Rust, alone or with a
    /// path inside the property. That path is spelled as the browser has it, which is how serde
    /// names the fields inside the property's value.
    #[must_use]
    pub fn updates_property(&self, property: &str) -> bool {
        self.updates.iter().chain(&self.field_updates).any(|path| {
            crate::errors::within(property, path) || crate::errors::within(path, property)
        }) || self.removals.iter().any(|removed| moves(removed, property))
    }

    /// Whether the request runs the method `action`: as an action the browser calls, or as the
    /// listener of an event the browser sends. `action` is the name the browser knows, or the
    /// method's name in Rust.
    #[must_use]
    pub fn calls_action(&self, action: &str) -> bool {
        self.calls
            .iter()
            .chain(&self.methods)
            .any(|call| call == action)
    }
}

/// Whether taking the item at `removed` out of its list moves what `path` names: `path` is a
/// later place in that list, or inside one.
fn moves(removed: &str, path: &str) -> bool {
    let Some((list, place)) = removed.rsplit_once('.') else {
        return false;
    };
    let Some(place) = crate::value::position(place) else {
        return false;
    };
    path.strip_prefix(list)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.split('.').next())
        .and_then(crate::value::position)
        .is_some_and(|later| later > place)
}

/// A lifecycle hook, as Livewire calls [`Component::hook`].
#[derive(Debug)]
#[non_exhaustive]
pub enum Hook<'a> {
    /// `mount`, with the parameters the component was mounted with.
    Mount(&'a Args<'a>),
    /// `boot`, on every request before `mount` or `hydrate`.
    Boot,
    /// `booted`, on every request after `mount` or `hydrate`.
    Booted,
    /// `hydrate`, when a request from the browser brings the component back.
    Hydrate,
    /// `dehydrate`, before the snapshot is taken.
    Dehydrate,
    /// `updating`, before the browser changes a property.
    Updating {
        /// The path, such as `form.email`.
        path: &'a str,
        /// The new value.
        value: &'a Value,
    },
    /// `updated`, after the browser changed a property.
    Updated {
        /// The path, such as `form.email`.
        path: &'a str,
        /// The new value.
        value: &'a Value,
    },
    /// `updating_<property>`.
    UpdatingProperty {
        /// The property, by its field's name in Rust, such as `form`.
        property: &'a str,
        /// The new value.
        value: &'a Value,
        /// The path inside the property, such as `email` for `form.email`.
        key: Option<&'a str>,
    },
    /// `updated_<property>`.
    UpdatedProperty {
        /// The property, by its field's name in Rust, such as `form`.
        property: &'a str,
        /// The new value.
        value: &'a Value,
        /// The path inside the property, such as `email` for `form.email`.
        key: Option<&'a str>,
    },
    /// `rendering`, before the view renders.
    Rendering,
    /// `rendered`, with the HTML.
    Rendered(&'a str),
    /// `authorize`, with what the request asks of the component.
    Authorize(&'a Attempt),
    /// `exception`, with an error an action or hook returned.
    Exception(&'a laravel::Error),
    /// `title`, for a full-page component's title.
    Title,
}

/// What a hook returned, when it matters.
#[derive(Debug)]
#[non_exhaustive]
pub enum HookOutcome {
    /// Nothing to report.
    Done,
    /// What `authorize` decided.
    Allowed(bool),
    /// Whether `exception` handled the error.
    Handled(bool),
    /// What `title` returned.
    Title(Option<String>),
}

/// A Livewire component: its actions, listeners, computed properties and lifecycle hooks,
/// implemented by `#[component]`.
///
/// The provided methods are what a component can do while it handles a request: dispatch
/// events, redirect, validate, and so on. They work inside actions, listeners and hooks, and
/// panic elsewhere.
pub trait Component: Properties {
    /// The component's name, such as `posts.create-post`, as templates and the browser know it.
    fn name() -> &'static str;

    /// The component's methods, as `#[component]` declares them.
    fn info() -> &'static ComponentInfo;

    /// Runs a lifecycle hook.
    fn hook<'a>(&'a mut self, hook: Hook<'a>) -> BoxFuture<'a, laravel::Result<HookOutcome>>;

    /// Calls an action or a listener's method.
    fn call<'a>(
        &'a mut self,
        method: &'a str,
        args: Args<'a>,
    ) -> BoxFuture<'a, laravel::Result<Value>>;

    /// The computed properties, for the template.
    fn computed<'a>(&'a self) -> BoxFuture<'a, laravel::Result<Map<String, Value>>>;

    /// The view to render, or `None` for the default `livewire.<name>` view.
    fn render<'a>(&'a mut self) -> BoxFuture<'a, laravel::Result<Option<laravel::view::View>>>;

    /// The actions and listeners whose name for the browser isn't the method's name in Rust:
    /// each name, with the method's.
    #[doc(hidden)]
    #[must_use]
    fn __methods() -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// The computed properties whose name in templates isn't the method's name in Rust: each
    /// name, with the method's.
    #[doc(hidden)]
    #[must_use]
    fn __computed() -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// The component's ID, which stays the same from request to request.
    #[track_caller]
    fn id(&self) -> String {
        Frame::expect("id()").id.clone()
    }

    /// Dispatches an event to the browser, where listeners of this and other components, and
    /// Alpine, receive it. Add parameters and choose who receives it on what this returns.
    #[track_caller]
    fn dispatch(&self, event: impl Into<String>) -> Dispatch {
        dispatch(Frame::expect("dispatch()"), event.into())
    }

    /// Adds an effect of your own to the response, for JavaScript of yours that reads
    /// `component.effects`, such as a `Livewire.hook("commit", ..)`. It is sent even when the
    /// component doesn't render.
    ///
    /// # Errors
    ///
    /// Fails for a name that Livewire uses itself, such as `html` or `redirect`, for a name that
    /// isn't 1 to 64 letters, digits, `_`, `-` and `.`, for `__proto__`, `constructor` and
    /// `prototype`, which every JavaScript object keeps for itself, and for a value that can't
    /// be serialized.
    #[track_caller]
    fn effect(&self, name: &str, value: impl Serialize) -> laravel::Result<()> {
        add_effect(&Frame::expect("effect()"), name, value)
    }

    /// Has the browser save a file once the request is done, as an action that returns a
    /// [`Download`] does: for an action that returns something else, or that only sometimes has
    /// a file.
    ///
    /// # Errors
    ///
    /// Fails for a file larger than `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES`, and with a `413` for one
    /// that makes the files of the request larger than that together: the request carries
    /// other components, and theirs count too. A file takes the place of one that the
    /// component sent before it in the same request.
    #[track_caller]
    fn download(&self, file: Download) -> laravel::Result<()> {
        set_download(&Frame::expect("download()"), file)
    }

    /// Sends the browser to `url` once the request is done. The component doesn't render again.
    ///
    /// `url` is a path, such as `/posts` or `posts?page=2`, or an `http` or `https` URL. Any
    /// other URL, such as `javascript:..`, fails the request with a `400` instead.
    #[track_caller]
    fn redirect(&self, url: impl Into<String>) {
        set_redirect(&Frame::expect("redirect()"), url.into(), false);
    }

    /// Sends the browser to `url` with `wire:navigate`, which swaps the page in without a full
    /// reload. `url` is a path or an `http` or `https` URL, as for [`redirect`](Self::redirect).
    #[track_caller]
    fn redirect_navigate(&self, url: impl Into<String>) {
        set_redirect(&Frame::expect("redirect_navigate()"), url.into(), true);
    }

    /// Leaves the component's HTML in the browser as it is for this request.
    #[track_caller]
    fn skip_render(&self) {
        Frame::expect("skip_render()").state().skip_render = true;
    }

    /// Runs a JavaScript expression in the browser once the request is done, with `$wire` and
    /// the component's element in scope.
    #[track_caller]
    fn js(&self, expression: impl Into<String>) {
        Frame::expect("js()").state().js.push(expression.into());
    }

    /// The request's session, on routes that have one.
    #[track_caller]
    fn session(&self) -> Option<Session> {
        let _ = Frame::expect("session()");
        Scope::current().and_then(|scope| scope.session())
    }

    /// Flashes a value to the session, such as a status message. Livewire keeps it for the next
    /// page only when the component redirects; otherwise it shows in this render and is gone.
    #[track_caller]
    fn flash(&self, key: &str, value: impl Serialize) {
        if let Some(session) = self.session() {
            session.flash(key, value);
        }
    }

    /// The component's validation errors.
    #[track_caller]
    fn errors(&self) -> ErrorBag {
        Frame::expect("errors()").state().errors.clone()
    }

    /// Adds a validation error for a field.
    #[track_caller]
    fn add_error(&self, field: impl Into<String>, message: impl Into<String>) {
        let field = field.into();
        Frame::expect("add_error()")
            .state()
            .errors
            .add(wire_path(Self::__fields(), &field), message);
    }

    /// Clears every validation error.
    #[track_caller]
    fn reset_validation(&self) {
        Frame::expect("reset_validation()").state().errors = ErrorBag::new();
    }

    /// Clears one field's validation errors. A `*` matches any one segment, as in `items.*.name`.
    #[track_caller]
    fn reset_error(&self, field: &str) {
        Frame::expect("reset_error()")
            .state()
            .errors
            .forget(&wire_path(Self::__fields(), field));
    }

    /// Checks every `#[validate(..)]` rule. When one fails, the error bag holds the messages and
    /// the error stops the action, with `?`, without failing the request.
    ///
    /// # Errors
    ///
    /// Fails with a validation error when a rule fails, and with an error of its own, which
    /// fails the request, when no property has `#[validate]`: there is nothing to check.
    #[track_caller]
    fn validate(&self) -> BoxFuture<'_, laravel::Result<()>> {
        let frame = Frame::expect("validate()");
        Box::pin(async move {
            no_rules::<Self>()?;
            match self.validate_properties().await {
                Ok(()) => {
                    frame.state().errors = ErrorBag::new();
                    Ok(())
                }
                Err(ValidationError::Invalid(invalid)) => Err(invalid.into()),
                Err(ValidationError::Failed(error)) => Err(error),
            }
        })
    }

    /// Checks the rules of one field, such as `form.email`, keeping the other fields' errors.
    /// Only the rules of the field's property run, and they see every property's value, or a
    /// form object's own fields where the property is one. A `*` stands for any one segment, so
    /// `items.*.name` checks the name of every item. A field whose list item or key isn't
    /// there, such as `items.0.name` of an empty list, is checked as missing, as Livewire's
    /// `validateOnly` checks it.
    ///
    /// # Errors
    ///
    /// Fails with a validation error when a rule fails, and with an error of its own, which
    /// fails the request, when no property of the component has `#[validate]`.
    #[track_caller]
    fn validate_only<'a>(&'a self, field: &'a str) -> BoxFuture<'a, laravel::Result<()>> {
        let frame = Frame::expect("validate_only()");
        let field = wire_path(Self::__fields(), field);
        Box::pin(async move {
            no_rules::<Self>()?;
            let field: &str = &field;
            let property = field.split('.').next().unwrap_or(field);
            frame.state().validating_only = Some(field.to_owned());
            let result = self.validate_property(property).await;
            frame.state().validating_only = None;
            crate::lifecycle::only_matching(&frame, field, result)
        })
    }

    /// Sets public properties back to their default values, or every one of them when
    /// `properties` is empty. A path inside a property, such as `form.title` or
    /// `form.content.foo`, sets that value back to the one a new component has there, and
    /// removes it where a new component has none, as Livewire's `reset('form.title')` does. A
    /// path with a `*`, or inside a model, is left as it is.
    fn reset(&mut self, properties: &[&str]) {
        let all: Vec<&str> = Self::properties()
            .iter()
            .map(|property| property.name)
            .collect();
        let chosen = if properties.is_empty() {
            all.as_slice()
        } else {
            properties
        };
        for property in chosen {
            let path = wire_path(Self::__fields(), property);
            if !self.reset_property(&path) {
                reset_path(self, &path);
            }
        }
    }

    /// Sets every public property back to its default value except `properties`.
    fn reset_except(&mut self, properties: &[&str]) {
        for property in Self::properties() {
            let kept = properties
                .iter()
                .any(|kept| wire_name(Self::__fields(), kept) == property.name);
            if !kept {
                self.reset_property(property.name);
            }
        }
    }

    /// Sets public properties from a map or a struct, such as `fill(json!({"title": "Hi"}))`.
    /// Names that aren't public properties are ignored. Locked properties may be filled: only the
    /// browser can't change them.
    fn fill<'a>(&'a mut self, values: impl Serialize) -> BoxFuture<'a, laravel::Result<()>> {
        let values = serde_json::to_value(values);
        Box::pin(async move {
            let Value::Object(values) = values? else {
                return Err(laravel::Error::msg("`fill` takes a map or a struct"));
            };
            for (name, value) in values {
                let name = wire_name(Self::__fields(), &name);
                match self.set_property(name, value).await {
                    Ok(()) | Err(InputError::Unknown(_)) => {}
                    Err(InputError::Invalid(value)) => {
                        return Err(laravel::Error::msg(value.message(name)));
                    }
                    Err(InputError::Failed(error)) => return Err(error),
                }
            }
            Ok(())
        })
    }

    /// Forgets a `#[computed]` property's value, so the next read computes it again.
    #[track_caller]
    fn forget_computed(&self, name: &str) {
        // By the name templates know it by, or by the method's name in Rust...
        let name = Self::__computed()
            .iter()
            .find(|(_, method)| *method == name)
            .map_or(name, |(template, _)| *template);
        Frame::expect("forget_computed()")
            .state()
            .computed
            .remove(name);
    }
}

/// Sets the value at a path inside a property, such as `form.title`, back to the one a new
/// component has there, or removes it where a new component has none. Returns whether it did: a
/// path with a `*`, a path that leads nowhere, or one inside a property whose value isn't read
/// at once, as a model's is read from the database, is left as it is.
fn reset_path<C: Component>(component: &mut C, path: &str) -> bool {
    use std::task::{Context, Poll, Waker};

    use crate::value::{REMOVAL, compact, position, segments, set_path};

    let Some((root, rest)) = path.split_once('.') else {
        return false;
    };
    let Some(segments) = segments(rest) else {
        return false;
    };
    if segments.contains(&"*") {
        return false;
    }
    let fresh = C::default();
    let (Some(Ok(mut current)), Some(Ok(fresh))) =
        (component.get_property(root), fresh.get_property(root))
    else {
        return false;
    };
    let replacement = segments
        .iter()
        .try_fold(&fresh, |value, segment| match value {
            Value::Object(entries) => entries.get(*segment),
            Value::Array(items) => position(segment).and_then(|place| items.get(place)),
            _ => None,
        })
        .cloned()
        .unwrap_or_else(|| Value::String(REMOVAL.to_owned()));
    let tombstone = Value::String(format!("{REMOVAL}:reset"));
    if set_path(&mut current, &segments, replacement, &tombstone).is_err() {
        return false;
    }
    let next = compact(&current, &tombstone);
    let mut setting = component.set_property(root, next);
    matches!(
        setting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    )
}

/// Refuses to validate a component that has no rules at all, as Livewire's
/// `MissingRulesException` does: a call to `validate` there checks nothing, which is a mistake.
fn no_rules<C: Component>() -> laravel::Result<()> {
    if C::properties().iter().any(|property| property.validated) {
        return Ok(());
    }
    Err(laravel::Error::msg(format!(
        "`{}` has no rules to validate: give the properties to check `#[validate(..)]`",
        C::name()
    )))
}

fn dispatch(frame: Arc<Frame>, event: String) -> Dispatch {
    let index = {
        let mut state = frame.state();
        state.dispatched.push(Dispatched {
            name: event,
            params: Value::Object(Map::new()),
            to_self: false,
            to: None,
        });
        state.dispatched.len() - 1
    };
    Dispatch { frame, index }
}

/// The effects livewire.js reads, which Livewire sends itself.
pub(crate) const BUILT_IN_EFFECTS: &[&str] = &[
    "dispatches",
    "download",
    "html",
    "js",
    "listeners",
    "redirect",
    "redirectUsingNavigate",
    "returns",
    "scripts",
    "url",
    "xjs",
];

/// Names that every JavaScript object gives a meaning of its own: code that copies the effects
/// into another object would change that object's prototype or constructor with them.
const OBJECT_NAMES: &[&str] = &["__proto__", "constructor", "prototype"];

pub(crate) fn set_download(frame: &Frame, file: Download) -> laravel::Result<()> {
    // The limit is the request's: one request carries many components, and each may answer
    // with a file. The request keeps the count, and the task that runs the component has the
    // request. A task that the component started has not, even with a `Current` that it was
    // given: a file from there would go uncounted, so it is no file. This comes first, since
    // a task of tokio's own has no application to read the limit from either...
    let Some(scope) = Scope::current() else {
        return Err(laravel::Error::msg(format!(
            "the download `{}` comes from a task that the component started, which has no request to count the file in: send it from the action itself",
            file.file_name()
        )));
    };
    let limit = crate::config::LivewireConfig::current()
        .max_download_kilobytes
        .saturating_mul(1024);
    if file.len() > limit {
        return Err(laravel::Error::msg(format!(
            "the download `{}` has {} bytes, more than LIVEWIRE_MAX_DOWNLOAD_KILOBYTES allows: serve a file that large from a route",
            file.file_name(),
            file.len()
        )));
    }
    // A second file from one component takes the place of its first...
    let replaced = frame.state().download.as_ref().map_or(0, Download::len);
    if !scope.admit_download(file.len(), replaced, limit) {
        return Err(crate::errors::refused(
            413,
            format!(
                "the download `{}` makes the files of this request larger together than LIVEWIRE_MAX_DOWNLOAD_KILOBYTES allows",
                file.file_name()
            ),
        ));
    }
    frame.state().download = Some(file);
    Ok(())
}

fn add_effect(frame: &Frame, name: &str, value: impl Serialize) -> laravel::Result<()> {
    let well_formed = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-.".contains(character));
    if !well_formed {
        return Err(laravel::Error::msg(format!(
            "`{}` can't name an effect: use 1 to 64 letters, digits, `_`, `-` and `.`",
            name.chars().take(80).collect::<String>()
        )));
    }
    if BUILT_IN_EFFECTS
        .iter()
        .any(|built_in| built_in.eq_ignore_ascii_case(name))
    {
        return Err(laravel::Error::msg(format!(
            "`{name}` is an effect that Livewire sends itself: give yours another name"
        )));
    }
    if OBJECT_NAMES.contains(&name) {
        return Err(laravel::Error::msg(format!(
            "`{name}` means something of its own to a JavaScript object: give the effect another name"
        )));
    }
    let value = serde_json::to_value(value)?;
    frame.state().effects.insert(name.to_owned(), value);
    Ok(())
}

/// The component that the current task is running: what [`current`] returns, for code that
/// has no `&self` of the component, such as a notification helper that an action calls. It
/// does what the component's own methods of the same names do.
///
/// What it adds goes to the browser with the answer to the request, so use it while the action
/// or the hook that the request runs is running. A task that the component starts may take it
/// along, but has no request of its own: a file sent from there is refused, since the request
/// couldn't count it against its limit.
///
/// ```no_run
/// # use laravel_livewire::prelude::*;
/// /// Shows a toast, from wherever an action happens to call it.
/// pub fn notify(message: &str) {
///     if let Some(component) = laravel_livewire::current() {
///         component.dispatch("notify").with("message", message);
///     }
/// }
///
/// #[derive(Default, Component)]
/// pub struct SaveSettings {}
///
/// #[component]
/// impl SaveSettings {
///     #[action]
///     fn save(&mut self) {
///         notify("Saved.");
///     }
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Current {
    frame: Arc<Frame>,
}

/// The component that the current task is running an action, a listener, a hook or a render
/// of, or `None` anywhere else: outside a request, in a route's own handler, in a task that the
/// component spawned.
#[must_use]
pub fn current() -> Option<Current> {
    Frame::current().map(|frame| Current { frame })
}

impl Current {
    /// The component's ID.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.frame.id
    }

    /// The component's name, such as `posts.create-post`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.frame.name
    }

    /// Dispatches an event to the browser, as [`Component::dispatch`] does.
    pub fn dispatch(&self, event: impl Into<String>) -> Dispatch {
        dispatch(Arc::clone(&self.frame), event.into())
    }

    /// Runs a JavaScript expression in the browser once the request is done, as
    /// [`Component::js`] does.
    pub fn js(&self, expression: impl Into<String>) {
        self.frame.state().js.push(expression.into());
    }

    /// Sends the browser to a path or an http(s) URL, as [`Component::redirect`] does.
    pub fn redirect(&self, url: impl Into<String>) {
        set_redirect(&self.frame, url.into(), false);
    }

    /// Sends the browser to a path or an http(s) URL with `wire:navigate`, as
    /// [`Component::redirect_navigate`] does.
    pub fn redirect_navigate(&self, url: impl Into<String>) {
        set_redirect(&self.frame, url.into(), true);
    }

    /// Flashes a value to the session, as [`Component::flash`] does.
    pub fn flash(&self, key: &str, value: impl Serialize) {
        if let Some(session) = Scope::current().and_then(|scope| scope.session()) {
            session.flash(key, value);
        }
    }

    /// Adds an effect of your own to the response, as [`Component::effect`] does.
    ///
    /// # Errors
    ///
    /// Fails as [`Component::effect`] does.
    pub fn effect(&self, name: &str, value: impl Serialize) -> laravel::Result<()> {
        add_effect(&self.frame, name, value)
    }

    /// Has the browser save a file once the request is done, as [`Component::download`] does.
    ///
    /// # Errors
    ///
    /// Fails as [`Component::download`] does, and in a task that the component started, which
    /// has no request to count the file in: send the file from the action itself.
    pub fn download(&self, file: Download) -> laravel::Result<()> {
        set_download(&self.frame, file)
    }

    /// Leaves the component's HTML in the browser as it is for this request.
    pub fn skip_render(&self) {
        self.frame.state().skip_render = true;
    }

    /// Adds a validation error for a field.
    pub fn add_error(&self, field: impl Into<String>, message: impl Into<String>) {
        let field = field.into();
        let fields = crate::registry::Registry::get()
            .find(self.frame.name)
            .map_or(&[][..], crate::registry::Registration::fields);
        self.frame
            .state()
            .errors
            .add(wire_path(fields, &field), message);
    }
}

/// A file for the browser to save, which an action returns:
///
/// ```no_run
/// use laravel_livewire::Download;
/// use laravel_livewire::prelude::*;
///
/// #[derive(Default, Component)]
/// pub struct ExportOrders {}
///
/// #[component]
/// impl ExportOrders {
///     #[action]
///     fn export(&self) -> Download {
///         Download::new("orders.csv", "id,total\n1,20\n").content_type("text/csv")
///     }
/// }
/// ```
///
/// The file travels inside the response, so it is for small files: one larger than
/// `LIVEWIRE_MAX_DOWNLOAD_KILOBYTES` fails the request, and so do the files of one request's
/// components when they are larger than that together. Serve large files from a route.
#[derive(Clone, PartialEq, Eq)]
pub struct Download {
    name: String,
    content: Vec<u8>,
    content_type: String,
}

impl fmt::Debug for Download {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Download")
            .field("name", &self.name)
            .field("bytes", &self.content.len())
            .field("content_type", &self.content_type)
            .finish()
    }
}

impl Download {
    /// A file named `name` with `content`, as `application/octet-stream` until
    /// [`content_type`](Self::content_type) says what it is.
    ///
    /// The browser gets the name without any directories and without characters that file
    /// systems or HTML give a meaning: `../../report.csv` is saved as `report.csv`.
    #[must_use]
    pub fn new(name: impl Into<String>, content: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            content: content.into(),
            content_type: "application/octet-stream".to_owned(),
        }
    }

    /// Says what kind of file it is, such as `text/csv`. Anything that isn't a media type, as
    /// `type/subtype` with an optional `charset`, is sent as `application/octet-stream`.
    #[must_use]
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = content_type.into();
        self
    }

    /// The file's size in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.content.len()
    }

    /// Whether the file is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    /// The name the browser saves the file under.
    #[must_use]
    pub fn file_name(&self) -> String {
        crate::html::file_name(&self.name)
    }

    /// The effect livewire.js saves a file from.
    pub(crate) fn to_effect(&self) -> Value {
        let mut effect = Map::new();
        effect.insert("name".to_owned(), Value::String(self.file_name()));
        effect.insert(
            "content".to_owned(),
            Value::String(crate::html::base64(&self.content)),
        );
        effect.insert(
            "contentType".to_owned(),
            Value::String(crate::html::media_type(&self.content_type)),
        );
        Value::Object(effect)
    }
}

fn set_redirect(frame: &Frame, url: String, navigate: bool) {
    let render = crate::config::LivewireConfig::current().render_on_redirect;
    let mut state = frame.state();
    if crate::html::is_safe_redirect(&url) {
        state.redirect = Some(url);
        state.navigate = navigate;
        state.skip_render = state.skip_render || !render;
    } else {
        state.refused_redirect = Some(url);
    }
}

/// An event a component dispatched, returned by [`Component::dispatch`] to add parameters and
/// choose who receives it.
///
/// ```no_run
/// # use laravel_livewire::prelude::*;
/// # #[derive(Default, Component)] pub struct Sidebar {}
/// # #[component] impl Sidebar {}
/// # #[derive(Default, Component)] pub struct Posts {}
/// # #[component]
/// # impl Posts {
/// #[action]
/// fn publish(&mut self) {
///     self.dispatch("post-published").with("id", 42).to::<Sidebar>();
/// }
/// # }
/// ```
#[derive(Debug)]
pub struct Dispatch {
    frame: Arc<Frame>,
    index: usize,
}

impl Dispatch {
    fn update(&self, change: impl FnOnce(&mut Dispatched)) {
        if let Some(dispatched) = self.frame.state().dispatched.get_mut(self.index) {
            change(dispatched);
        }
    }

    /// Adds a named parameter, which a listener receives as its parameter of that name.
    pub fn with(self, name: &str, value: impl Serialize) -> Self {
        let value = serde_json::to_value(value).unwrap_or(Value::Null);
        self.update(|dispatched| {
            if !dispatched.params.is_object() {
                dispatched.params = Value::Object(Map::new());
            }
            if let Value::Object(params) = &mut dispatched.params {
                params.insert(name.to_owned(), value);
            }
        });
        self
    }

    /// Replaces the parameters: a map for parameters by name, or a list for parameters by
    /// position.
    pub fn params(self, params: impl Serialize) -> Self {
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        self.update(|dispatched| dispatched.params = params);
        self
    }

    /// Sends the event only to components of type `C`.
    pub fn to<C: Component>(self) -> Self {
        self.to_component(C::name())
    }

    /// Sends the event only to components named `name`.
    pub fn to_component(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.update(|dispatched| {
            dispatched.to = Some(name);
            dispatched.to_self = false;
        });
        self
    }

    /// Sends the event only to the component that dispatched it.
    pub fn to_self(self) -> Self {
        self.update(|dispatched| {
            dispatched.to_self = true;
            dispatched.to = None;
        });
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A component whose `form_data` is `data` to the browser, beside a field named `data`.
    /// The derive refuses two names that cross like these; the lookup takes the browser's
    /// name first all the same.
    const FIELDS: &[(&str, &str)] = &[
        ("tableSearch", "table_search"),
        ("data", "form_data"),
        ("oldData", "data"),
        ("plain", "plain"),
    ];

    #[test]
    fn rust_code_names_a_property_either_way() {
        assert_eq!(wire_name(FIELDS, "table_search"), "tableSearch");
        assert_eq!(wire_name(FIELDS, "tableSearch"), "tableSearch");
        assert_eq!(wire_name(FIELDS, "form_data"), "data");
        // A name that the browser has is that property, whatever Rust calls another.
        assert_eq!(wire_name(FIELDS, "data"), "data");
        assert_eq!(wire_name(FIELDS, "plain"), "plain");
        assert_eq!(wire_name(FIELDS, "unknown"), "unknown");

        assert_eq!(wire_path(FIELDS, "table_search"), "tableSearch");
        assert_eq!(wire_path(FIELDS, "form_data.first_name"), "data.first_name");
        assert_eq!(wire_path(FIELDS, "data.0.name"), "data.0.name");
        assert_eq!(
            wire_path(FIELDS, "unknown.table_search"),
            "unknown.table_search"
        );
        assert_eq!(wire_path(FIELDS, ""), "");
    }

    #[test]
    fn an_attempt_answers_to_both_names() {
        let attempt = Attempt {
            updates: vec!["tableSearch".to_owned(), "data.email".to_owned()],
            field_updates: vec!["table_search".to_owned(), "form_data.email".to_owned()],
            calls: vec!["mountAction".to_owned()],
            methods: vec!["mount_action".to_owned()],
            ..Attempt::default()
        };
        assert!(
            attempt.updates_property("tableSearch") && attempt.updates_property("table_search")
        );
        assert!(attempt.updates_property("data") && attempt.updates_property("form_data"));
        assert!(attempt.updates_property("form_data.email"));
        assert!(!attempt.updates_property("table") && !attempt.updates_property("form"));
        assert!(attempt.calls_action("mountAction") && attempt.calls_action("mount_action"));
        assert!(!attempt.calls_action("mount"));
        // What the browser sent is listed as it sent it.
        assert_eq!(attempt.updates(), ["tableSearch", "data.email"]);
        assert_eq!(attempt.calls(), ["mountAction"]);
    }

    #[test]
    fn a_check_on_a_path_hears_of_what_is_around_it() {
        let attempt = |updates: &[&str], removals: &[&str]| Attempt {
            updates: updates.iter().map(|path| (*path).to_owned()).collect(),
            removals: removals.iter().map(|path| (*path).to_owned()).collect(),
            ..Attempt::default()
        };
        // The whole brings its parts along.
        let whole = attempt(&["member"], &[]);
        assert!(whole.updates_property("member") && whole.updates_property("member.role"));
        assert!(!whole.updates_property("members") && !whole.updates_property("member_id"));
        // A part is a change of the whole, and of what is inside the part.
        let part = attempt(&["team.owner"], &[]);
        assert!(part.updates_property("team") && part.updates_property("team.owner.name"));
        assert!(!part.updates_property("team.name") && !part.updates_property("team.own"));
        // An item that leaves a list moves the ones after it, and none before it.
        let removed = attempt(&["members.1"], &["members.1"]);
        assert!(removed.updates_property("members.1.role"));
        assert!(removed.updates_property("members.2.role"));
        assert!(removed.updates_property("members.10"));
        assert!(!removed.updates_property("members.0.role"));
        assert!(!removed.updates_property("others.2.role"));
        let nested = attempt(&["teams.0.members.3"], &["teams.0.members.3"]);
        assert!(nested.updates_property("teams.0.members.4.role"));
        assert!(!nested.updates_property("teams.1.members.4.role"));
        assert!(!nested.updates_property("teams.0.members.2.role"));
        // A new value in a place moves nothing.
        let set = attempt(&["members.1"], &[]);
        assert!(set.updates_property("members.1.role") && !set.updates_property("members.2"));
        // A place is spelled one way, so nothing else is a later place.
        assert!(!moves("members.1", "members.02"));
        assert!(!moves("members.01", "members.2"));
        assert!(!moves("members", "members.2") && !moves("1", "2"));
    }

    #[test]
    fn effect_names_are_checked() {
        let frame = Frame::new("id".to_owned(), "test", ErrorBag::new());
        for name in ["partials", "my.effect-1", "a", &"n".repeat(64)] {
            assert!(add_effect(&frame, name, true).is_ok(), "{name}");
        }
        // What a JavaScript object keeps for itself is no effect's name; what only looks like
        // it is.
        for name in ["__proto__", "constructor", "prototype"] {
            let refused = add_effect(&frame, name, true).unwrap_err();
            assert!(
                refused.to_string().contains("JavaScript"),
                "{name}: {refused}"
            );
        }
        for name in ["proto", "__proto", "Constructor", "prototypes"] {
            assert!(add_effect(&frame, name, true).is_ok(), "{name}");
        }
        for name in [
            "html",
            "HTML",
            "returns",
            "redirect",
            "redirectUsingNavigate",
            "REDIRECTUSINGNAVIGATE",
            "dispatches",
            "download",
            "url",
            "xjs",
            "js",
            "scripts",
            "listeners",
            "",
            "two words",
            "sl/ash",
            "quote\"",
            "caf\u{e9}",
            &"n".repeat(65),
        ] {
            assert!(add_effect(&frame, name, true).is_err(), "{name}");
        }
        assert_eq!(frame.state().effects.len(), 8);
    }
}
