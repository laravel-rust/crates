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
mod persistent;
mod provider;
mod registry;
mod snapshot;
mod testing;
mod value;

use std::pin::Pin;

pub use crate::assets::{LIVEWIRE_JS_VERSION, scripts, styles};
pub use crate::component::{
    Args, Attempt, Component, ComponentInfo, Dispatch, Hook, HookOutcome, InputError, InvalidValue,
    Properties, PropertyInfo,
};
pub use crate::config::LivewireConfig;
pub use crate::endpoint::update;
pub use crate::errors::ErrorBag;
pub use crate::kind::WireModel;
pub use crate::middleware::HandleComponents;
pub use crate::model_key::ModelKey;
pub use crate::page::page;
pub use crate::provider::LivewireServiceProvider;
pub use crate::registry::Registration;
pub use crate::testing::{Livewire, PendingTest, Testable};
pub use laravel_livewire_macros::{Component, component};

/// A boxed future that can move between threads, as the traits' methods return.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a component's module needs: `use laravel_livewire::prelude::*;`.
pub mod prelude {
    pub use crate::{Attempt, Component, component};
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
        Kind, ModelCheckModel, ModelCheckPlain, ModelKind, ModelListKind, ModelProbe, NotAModel,
        OptionalModelKind, PlainKind, UseModelKeyForAModelInsideAnotherType,
    };
    pub use crate::registry::{Registration, component_name};

    use crate::frame::{Frame, Scope};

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

    /// What an action returned, for the browser.
    ///
    /// # Errors
    ///
    /// Fails when the value can't be serialized.
    pub fn returned<T: Serialize>(value: T) -> laravel::Result<Value> {
        Ok(serde_json::to_value(value)?)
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
