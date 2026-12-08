#![doc = include_str!("../README.md")]

extern crate self as laravel_livewire;

mod assets;
mod commands;
mod component;
mod config;
mod endpoint;
mod errors;
mod frame;
mod html;
mod internals;
mod kind;
mod lifecycle;
mod middleware;
mod model_key;
mod page;
mod pagination;
mod persistent;
mod provider;
mod registry;
mod snapshot;
mod testing;
mod value;
mod wireable;

use std::pin::Pin;

pub use crate::assets::{LIVEWIRE_JS_VERSION, scripts, styles};
pub use crate::component::{
    Args, Attempt, Component, ComponentInfo, Current, Dispatch, Download, Hook, HookOutcome,
    InputError, InvalidValue, Properties, PropertyInfo, UrlBinding, UrlProperty, current,
};
pub use crate::config::LivewireConfig;
pub use crate::endpoint::update;
pub use crate::errors::ErrorBag;
pub use crate::kind::WireModel;
pub use crate::middleware::HandleComponents;
pub use crate::model_key::ModelKey;
pub use crate::page::{Child, Page, child, page};
pub use crate::pagination::Paginators;
pub use crate::persistent::persistent_middleware;
pub use crate::provider::LivewireServiceProvider;
pub use crate::registry::Registration;
pub use crate::testing::{Livewire, PendingTest, Testable};
pub use crate::wireable::Wireable;
pub use laravel_livewire_macros::{Component, Wireable, component};

/// A boxed future that can move between threads, as the traits' methods return.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a component's module needs: `use laravel_livewire::prelude::*;`.
pub mod prelude {
    pub use crate::{Attempt, Component, Wireable, component};
}

/// What the macros' code calls. Not public API.
#[doc(hidden)]
pub mod __private {
    use std::sync::Arc;

    use laravel::http::Request;
    use serde::Serialize;

    pub use inventory;
    pub use serde_json::Value;

    pub use crate::BoxFuture;
    pub use crate::kind::{
        AModelHasNoPlaceInAQueryString, AModelIsNeverWireable, AdmitsPaginators, AdmitsPlain, Kind,
        ModelCheckModel, ModelCheckPlain, ModelKind, ModelListKind, ModelProbe, NotAModel,
        OptionalModelKind, PlainKind, TravelsAsJson, TravelsByKey, TravelsModel, TravelsPlain,
        UrlModel, UrlPaginators, UrlPlain, bound_to_url,
    };
    pub use crate::pagination::{IsPaginators, paginate};
    pub use crate::registry::{Registration, component_name};
    pub use crate::wireable::{Sealed, wireable};

    use crate::Properties;
    use crate::frame::{Frame, Scope};

    /// Held while a component's own code runs: a hook, an action, a listener, `render` or a
    /// computed property. Dropping it makes the request forget the models it read for properties
    /// and arguments, because the code may have changed them.
    #[derive(Debug)]
    #[must_use = "the request forgets its models when this is dropped"]
    pub struct ComponentCode(());

    impl Drop for ComponentCode {
        fn drop(&mut self) {
            if let Some(scope) = Scope::current() {
                scope.forget_models();
            }
        }
    }

    /// Marks a run of a component's own code.
    pub const fn component_code() -> ComponentCode {
        ComponentCode(())
    }

    /// The refusal of state that lacks one of the component's properties: it was signed for
    /// another version of the component, such as one whose properties had other names, and a
    /// page that sends it is offered a reload.
    pub fn stale_state(property: &str) -> laravel::Error {
        crate::errors::refused(
            419,
            format!(
                "the page's state has no `{property}`: it is from another version of the component"
            ),
        )
    }

    /// Checks `rules` against every property of the component, as the template sees them, so
    /// that a rule which reads another field finds it, whether that field has rules or not.
    pub fn validate<P: Properties>(
        properties: &P,
        rules: laravel::validation::Rules,
    ) -> BoxFuture<'_, Result<(), laravel::validation::ValidationError>> {
        Box::pin(async move {
            let mut input = properties
                .template_properties()
                .map_err(laravel::validation::ValidationError::Failed)?;
            // `confirmed` looks for `<name>_confirmation` beside the field it checks. Where the
            // browser has names of its own, the confirmation's is another, such as
            // `passwordConfirmation`: the rule gets it under the name it looks for too...
            let fields = P::__fields();
            for (wire, field) in fields {
                let Some(base) = field.strip_suffix("_confirmation") else {
                    continue;
                };
                let expected =
                    format!("{}_confirmation", crate::component::wire_name(fields, base));
                if *wire != expected
                    && !input.contains_key(&expected)
                    && let Some(value) = input.get(*wire).cloned()
                {
                    input.insert(expected, value);
                }
            }
            // `validate_only` of a field whose list item or key isn't there, such as
            // `items.0.name` of an empty list: an empty item takes its place, so that the
            // field's rules run, and fail where it is required, as Livewire's `validateOnly`
            // checks a field that the data doesn't have...
            if let Some(field) =
                Frame::current().and_then(|frame| frame.state().validating_only.clone())
            {
                make_room(&mut input, &field);
            }
            rules.validate(&input).await
        })
    }

    /// Checks a form object, the struct in the property `name`, with its own rules against its
    /// own value, as Livewire checks a form object: its messages call its fields by their own
    /// names, such as "The title field is required.", and its rules see its fields, a rule of
    /// your own included. The messages' keys get the property's name in front, as `form.title`.
    pub fn validate_form<'a, P: Properties>(
        properties: &'a P,
        name: &'static str,
        rules: laravel::validation::Rules,
    ) -> BoxFuture<'a, Result<(), laravel::validation::ValidationError>> {
        use laravel::validation::{InvalidInput, ValidationError};

        Box::pin(async move {
            let mut input = properties
                .template_properties()
                .map_err(ValidationError::Failed)?;
            let Some(Value::Object(mut form)) = input.remove(name) else {
                return Ok(());
            };
            // `validate_only` of a field in an item that isn't there, as in `validate()`...
            if let Some(field) =
                Frame::current().and_then(|frame| frame.state().validating_only.clone())
                && let Some(within) = field
                    .strip_prefix(name)
                    .and_then(|rest| rest.strip_prefix('.'))
            {
                make_room(&mut form, within);
            }
            match rules.validate(&form).await {
                Ok(()) => Ok(()),
                Err(ValidationError::Invalid(invalid)) => {
                    let mut prefixed = InvalidInput::new();
                    for (field, messages) in invalid.errors() {
                        for message in messages {
                            prefixed.add(format!("{name}.{field}"), message.clone());
                        }
                    }
                    Err(ValidationError::Invalid(prefixed))
                }
                Err(error) => Err(error),
            }
        })
    }

    /// The outcome of the checks that `validate_properties` runs: the first error of a check
    /// that couldn't run, or else the messages of every check that failed, in their order.
    ///
    /// # Errors
    ///
    /// Fails with every message, or with the first check that couldn't run.
    pub fn merge_validation(
        results: Vec<Result<(), laravel::validation::ValidationError>>,
    ) -> Result<(), laravel::validation::ValidationError> {
        use laravel::validation::{InvalidInput, ValidationError};

        let mut merged = InvalidInput::new();
        for result in results {
            match result {
                Ok(()) => {}
                Err(ValidationError::Invalid(invalid)) => {
                    for (field, messages) in invalid.errors() {
                        for message in messages {
                            merged.add(field.clone(), message.clone());
                        }
                    }
                }
                Err(error) => return Err(error),
            }
        }
        if merged.is_empty() {
            Ok(())
        } else {
            Err(ValidationError::Invalid(merged))
        }
    }

    /// Adds the empty objects that `field` passes through where `input` has no list item or key
    /// for them, and leaves what is there as it is. A path with a `*` adds nothing.
    fn make_room(input: &mut Map, field: &str) {
        let Some(segments) = crate::value::segments(field) else {
            return;
        };
        if segments.contains(&"*") {
            return;
        }
        let Some((first, rest)) = segments.split_first() else {
            return;
        };
        let Some(mut current) = input.get_mut(*first) else {
            return;
        };
        // Every segment but the field's own: the field stays missing, for its rules to see...
        for segment in rest.iter().take(rest.len().saturating_sub(1)) {
            if current.is_null() {
                *current = Value::Object(Map::new());
            }
            current = match current {
                Value::Object(entries) => entries
                    .entry((*segment).to_owned())
                    .or_insert_with(|| Value::Object(Map::new())),
                Value::Array(items) => {
                    let Some(place) = crate::value::position(segment) else {
                        return;
                    };
                    if place == items.len() {
                        items.push(Value::Object(Map::new()));
                    }
                    match items.get_mut(place) {
                        Some(item) => item,
                        None => return,
                    }
                }
                _ => return,
            };
        }
    }

    /// A property's value as the snapshot stores it, with the property's name in the error of a
    /// model that can't go to the browser.
    ///
    /// # Errors
    ///
    /// Fails as `dehydrated` does, naming `name` where the value is a model that isn't in the
    /// database.
    pub fn dehydrated(name: &str, dehydrated: laravel::Result<Value>) -> laravel::Result<Value> {
        dehydrated.map_err(
            |error| match error.downcast_ref::<crate::kind::UnsavedModel>() {
                Some(unsaved) => laravel::Error::msg(unsaved.message(name)),
                None => error,
            },
        )
    }

    /// A JSON map, as properties are dehydrated into.
    pub type Map = serde_json::Map<String, Value>;

    /// The request the component is handling.
    ///
    /// # Errors
    ///
    /// Fails outside a request that Livewire handles.
    pub fn request() -> laravel::Result<Arc<Request>> {
        Scope::current()
            .and_then(|scope| scope.request())
            .ok_or_else(|| {
                laravel::Error::msg(
                    "a `&Request` parameter works only while Livewire handles a request",
                )
            })
    }

    /// What an action may return: a value for the browser's JavaScript, or a file for the
    /// browser to save.
    pub trait Returned {
        /// The value the browser's call resolves to.
        ///
        /// # Errors
        ///
        /// Fails when the value can't be serialized, or the file is too large to send.
        fn into_returned(self) -> laravel::Result<Value>;
    }

    impl<T: Serialize> Returned for T {
        fn into_returned(self) -> laravel::Result<Value> {
            Ok(serde_json::to_value(self)?)
        }
    }

    impl Returned for crate::Download {
        fn into_returned(self) -> laravel::Result<Value> {
            match Frame::current() {
                Some(frame) => crate::component::set_download(&frame, self)?,
                None => drop(self),
            }
            Ok(Value::Null)
        }
    }

    /// What an action returned, for the browser.
    ///
    /// # Errors
    ///
    /// Fails when the value can't be serialized, or a file is too large to send.
    pub fn returned<T: Returned>(value: T) -> laravel::Result<Value> {
        value.into_returned()
    }

    /// A computed property's value, for the template.
    ///
    /// # Errors
    ///
    /// Fails when the value can't be serialized.
    pub fn to_template<T: Serialize>(value: &T) -> laravel::Result<Value> {
        Ok(serde_json::to_value(value)?)
    }

    /// The error for a method the browser may not call.
    pub fn not_callable(method: &str) -> laravel::Error {
        crate::errors::refused(404, format!("`{method}` can't be called from the browser"))
    }

    /// What `authorize` returns: nothing, or whether the request may go on.
    pub trait Allowed {
        /// Whether the request may go on.
        fn allowed(self) -> bool;
    }

    impl Allowed for () {
        fn allowed(self) -> bool {
            true
        }
    }

    impl Allowed for bool {
        fn allowed(self) -> bool {
            self
        }
    }

    /// Whether `authorize` let the request go on.
    pub fn allowed<T: Allowed>(value: T) -> bool {
        value.allowed()
    }

    /// What `exception` returns: nothing, or whether it handled the error.
    pub trait Handled {
        /// Whether the error was handled.
        fn handled(self) -> bool;
    }

    impl Handled for () {
        fn handled(self) -> bool {
            false
        }
    }

    impl Handled for bool {
        fn handled(self) -> bool {
            self
        }
    }

    /// Whether `exception` handled the error.
    pub fn handled<T: Handled>(value: T) -> bool {
        value.handled()
    }

    /// What `title` returns.
    pub trait IntoTitle {
        /// The title.
        fn into_title(self) -> Option<String>;
    }

    impl IntoTitle for String {
        fn into_title(self) -> Option<String> {
            Some(self)
        }
    }

    impl IntoTitle for &str {
        fn into_title(self) -> Option<String> {
            Some(self.to_owned())
        }
    }

    impl<T: IntoTitle> IntoTitle for Option<T> {
        fn into_title(self) -> Option<String> {
            self.and_then(IntoTitle::into_title)
        }
    }

    /// The page title `title` returned.
    pub fn title<T: IntoTitle>(value: T) -> Option<String> {
        value.into_title()
    }

    /// What `render` returns: a view, or none for the default view.
    pub trait IntoView {
        /// The view.
        fn into_view(self) -> Option<laravel::view::View>;
    }

    impl IntoView for laravel::view::View {
        fn into_view(self) -> Option<laravel::view::View> {
            Some(self)
        }
    }

    impl IntoView for Option<laravel::view::View> {
        fn into_view(self) -> Option<laravel::view::View> {
            self
        }
    }

    /// The view `render` returned.
    pub fn rendered_view<T: IntoView>(value: T) -> Option<laravel::view::View> {
        value.into_view()
    }

    fn remembered<T: Clone + Send + Sync + 'static>(frame: &Frame, name: &str) -> Option<T> {
        frame
            .state()
            .computed
            .get(name)
            .and_then(|value| value.downcast_ref::<T>())
            .cloned()
    }

    fn remember<T: Clone + Send + Sync + 'static>(frame: &Frame, name: &'static str, value: &T) {
        frame.state().computed.insert(name, Arc::new(value.clone()));
    }

    /// A computed property's value, computed once per request.
    pub fn computed_value<T: Clone + Send + Sync + 'static>(
        name: &'static str,
        compute: impl FnOnce() -> T,
    ) -> T {
        let Some(frame) = Frame::current() else {
            return compute();
        };
        if let Some(value) = remembered(&frame, name) {
            return value;
        }
        let value = compute();
        remember(&frame, name, &value);
        value
    }

    /// A computed property's value, computed once per request unless computing it fails.
    ///
    /// # Errors
    ///
    /// Fails as `compute` fails.
    pub fn computed_result<T: Clone + Send + Sync + 'static, E>(
        name: &'static str,
        compute: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let Some(frame) = Frame::current() else {
            return compute();
        };
        if let Some(value) = remembered(&frame, name) {
            return Ok(value);
        }
        let value = compute()?;
        remember(&frame, name, &value);
        Ok(value)
    }

    /// An async computed property's value, computed once per request.
    pub async fn computed_value_async<T: Clone + Send + Sync + 'static>(
        name: &'static str,
        compute: impl Future<Output = T>,
    ) -> T {
        let Some(frame) = Frame::current() else {
            return compute.await;
        };
        if let Some(value) = remembered(&frame, name) {
            return value;
        }
        let value = compute.await;
        remember(&frame, name, &value);
        value
    }

    /// An async computed property's value, computed once per request unless computing it fails.
    ///
    /// # Errors
    ///
    /// Fails as `compute` fails.
    pub async fn computed_result_async<T: Clone + Send + Sync + 'static, E>(
        name: &'static str,
        compute: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let Some(frame) = Frame::current() else {
            return compute.await;
        };
        if let Some(value) = remembered(&frame, name) {
            return Ok(value);
        }
        let value = compute.await?;
        remember(&frame, name, &value);
        Ok(value)
    }
}
