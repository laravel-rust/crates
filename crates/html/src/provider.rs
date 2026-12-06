//! The service provider.

use std::fmt;
use std::sync::Arc;

use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::view::Html;
use laravel::view::minijinja::Value;

use crate::Builder;
use crate::template::{Macros, TemplateHtml, TemplateScope, macro_name};

/// Adds the `html()` function to your templates.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_html::HtmlServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(HtmlServiceProvider::new());
/// });
/// # let _ = app;
/// ```
///
/// The provider has nothing to configure. The builder you use in Rust, [`html`](crate::html)
/// and [`HtmlBuilder`](crate::HtmlBuilder), works without it.
#[derive(Clone, Default)]
pub struct HtmlServiceProvider {
    macros: Macros,
}

impl HtmlServiceProvider {
    /// The provider, with the methods `html()` comes with.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a method of your own to `html()` in templates.
    ///
    /// The closure gets a builder that fills fields in as `html()` does in the template, and
    /// the arguments the template passed. It returns the markup to write:
    ///
    /// ```no_run
    /// use laravel::Application;
    /// use laravel::view::minijinja::Value;
    /// use laravel_html::HtmlServiceProvider;
    ///
    /// let html = HtmlServiceProvider::new().with_macro("yes_no", |html, args| {
    ///     let name = args.first().and_then(Value::as_str).unwrap_or_default();
    ///
    ///     Ok(html
    ///         .div((
    ///             html.label((html.radio(name, 1), " Yes")),
    ///             html.label((html.radio(name, 0), " No")),
    ///         ))
    ///         .class("yes-no")
    ///         .render())
    /// });
    ///
    /// let app = Application::configure().with_providers(move |providers| {
    ///     providers.add(html.clone());
    /// });
    /// # let _ = app;
    /// ```
    ///
    /// ```html
    /// {{ html().yes_no("newsletter") }}
    /// ```
    ///
    /// A template may write the name in camel case too, as `html().yesNo(..)`. A method that
    /// has the name of one `html()` comes with is never called, because the built-in one is.
    #[must_use]
    pub fn with_macro(
        mut self,
        name: &str,
        function: impl for<'a> Fn(&Builder<TemplateScope<'a>>, &[Value]) -> laravel::Result<Html>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.macros.insert(macro_name(name), Arc::new(function));
        self
    }
}

impl fmt::Debug for HtmlServiceProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HtmlServiceProvider")
            .field("macros", &self.macros.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl ServiceProvider for HtmlServiceProvider {
    fn register(&self, app: &mut Registrar) {
        let macros = Arc::new(self.macros.clone());

        app.views().minijinja(move |environment| {
            environment.add_global(
                "html",
                Value::from_object(TemplateHtml {
                    macros: Arc::clone(&macros),
                }),
            );
        });
    }
}
