//! What a component is: the traits `#[derive(Component)]` and `#[component]` implement, and the
//! methods every component gets.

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
    /// The property's name, which is the field's.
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
    /// field find it.
    fn validate_property(&self, name: &str) -> BoxFuture<'_, Result<(), ValidationError>>;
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
#[derive(Debug, Clone, Default)]
pub struct Attempt {
    pub(crate) mounting: bool,
    pub(crate) updates: Vec<String>,
    pub(crate) calls: Vec<String>,
    pub(crate) events: Vec<String>,
}

impl Attempt {
    /// Whether the component is being mounted, rather than updated by the browser.
    #[must_use]
    pub const fn is_mounting(&self) -> bool {
        self.mounting
    }

    /// The property paths the browser changes, such as `form.email`.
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

    /// Whether the browser changes `property` or anything inside it.
    #[must_use]
    pub fn updates_property(&self, property: &str) -> bool {
        self.updates
            .iter()
            .any(|path| crate::errors::within(property, path))
    }

    /// Whether the request runs the method `action`: as an action the browser calls, or as the
    /// listener of an event the browser sends.
    #[must_use]
    pub fn calls_action(&self, action: &str) -> bool {
        self.calls.iter().any(|call| call == action)
    }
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
        /// The property, such as `form`.
        property: &'a str,
        /// The new value.
        value: &'a Value,
        /// The path inside the property, such as `email` for `form.email`.
        key: Option<&'a str>,
    },
    /// `updated_<property>`.
    UpdatedProperty {
        /// The property, such as `form`.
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

    /// The component's ID, which stays the same from request to request.
    #[track_caller]
    fn id(&self) -> String {
        Frame::expect("id()").id.clone()
    }

    /// Dispatches an event to the browser, where listeners of this and other components, and
    /// Alpine, receive it. Add parameters and choose who receives it on what this returns.
    #[track_caller]
    fn dispatch(&self, event: impl Into<String>) -> Dispatch {
        let frame = Frame::expect("dispatch()");
        let index = {
            let mut state = frame.state();
            state.dispatched.push(Dispatched {
                name: event.into(),
                params: Value::Object(Map::new()),
                to_self: false,
                to: None,
            });
            state.dispatched.len() - 1
        };
        Dispatch { frame, index }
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
        Frame::expect("add_error()")
            .state()
            .errors
            .add(field, message);
    }

    /// Clears every validation error.
    #[track_caller]
    fn reset_validation(&self) {
        Frame::expect("reset_validation()").state().errors = ErrorBag::new();
    }

    /// Clears one field's validation errors. A `*` matches any one segment, as in `items.*.name`.
    #[track_caller]
    fn reset_error(&self, field: &str) {
        Frame::expect("reset_error()").state().errors.forget(field);
    }

    /// Checks every `#[validate(..)]` rule. When one fails, the error bag holds the messages and
    /// the error stops the action, with `?`, without failing the request.
    #[track_caller]
    fn validate(&self) -> BoxFuture<'_, laravel::Result<()>> {
        let frame = Frame::expect("validate()");
        Box::pin(async move {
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
    /// Only the rules of the field's property run, and they see every property's value.
    #[track_caller]
    fn validate_only<'a>(&'a self, field: &'a str) -> BoxFuture<'a, laravel::Result<()>> {
        let frame = Frame::expect("validate_only()");
        let property = field.split('.').next().unwrap_or(field);
        Box::pin(async move {
            crate::lifecycle::only(&frame, &[field], self.validate_property(property).await)
        })
    }

    /// Sets public properties back to their default values, or every one of them when
    /// `properties` is empty.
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
            self.reset_property(property);
        }
    }

    /// Sets every public property back to its default value except `properties`.
    fn reset_except(&mut self, properties: &[&str]) {
        for property in Self::properties() {
            if !properties.contains(&property.name) {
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
                match self.set_property(&name, value).await {
                    Ok(()) | Err(InputError::Unknown(_)) => {}
                    Err(InputError::Invalid(value)) => {
                        return Err(laravel::Error::msg(value.message(&name)));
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
        Frame::expect("forget_computed()")
            .state()
            .computed
            .remove(name);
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
