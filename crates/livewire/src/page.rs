//! Full-page components, routed directly and rendered in a layout.

use std::marker::PhantomData;
use std::sync::Arc;

use laravel::http::{IntoResponse, Redirect, Request, Response};
use laravel::view::{Html, IntoViewData, ViewData};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::component::Component;
use crate::config::LivewireConfig;
use crate::frame::Scope;
use crate::html;
use crate::lifecycle::{self, Mounting, Origin, Previous, redirect_of};
use crate::registry::{Registration, Registry};

/// The route handler that renders the component `C` as a whole page, in its layout:
///
/// ```no_run
/// # use laravel_livewire::prelude::*;
/// # #[derive(Default, Component)] pub struct ShowPost { pub post: i64 }
/// # #[component] impl ShowPost {}
/// use laravel::routing::Router;
///
/// pub fn routes(route: &mut Router) {
///     route.get("/posts/{post}", laravel_livewire::page::<ShowPost>);
/// }
/// ```
///
/// Route parameters go to `mount` by name, and to public properties of the same name. The
/// layout is the component's own, from `#[component(layout = "..")]`, or `LIVEWIRE_LAYOUT`; it
/// receives the component's HTML as `slot` and the page title as `title`.
///
/// # Errors
///
/// Fails with a `404` when a route parameter doesn't fit the type of its property or of its
/// `mount` parameter, as a parameter that doesn't parse does for the framework's own handlers,
/// and as mounting and rendering the component and its layout fail.
pub async fn page<C: Component>(request: Request) -> laravel::Result<Response> {
    Page::<C>::new().render(request).await
}

/// A full page of the component `C`, set up by a route's own handler: with parameters that the
/// handler chooses, and with a layout and its data chosen while the application runs. One type
/// of component can then serve many routes.
///
/// ```no_run
/// # use laravel_livewire::prelude::*;
/// # #[derive(Default, Component)]
/// # pub struct ListRecords { #[locked] pub resource: String }
/// # #[component] impl ListRecords { fn mount(&mut self, resource: String) { self.resource = resource; } }
/// use laravel::http::{Request, Response};
/// use laravel::routing::Router;
/// use laravel::view::data;
/// use laravel_livewire::Page;
///
/// async fn posts(request: Request) -> laravel::Result<Response> {
///     Page::<ListRecords>::new()
///         .param("resource", "posts")
///         .layout("layouts.admin", data! { section => "Posts" })
///         .render(request)
///         .await
/// }
///
/// pub fn routes(route: &mut Router) {
///     route.get("/admin/posts", posts);
/// }
/// ```
///
/// A parameter goes to `mount` by name, and to the public property of that name, as a route's
/// parameter does, and it wins over a route's parameter and over a `#[url]` value of the same
/// name: what the handler gives never comes from the browser. Updates from the page go through
/// the route's [persistent middleware](crate::LivewireServiceProvider::persistent_middleware) as
/// for any other page, but not through the handler, so a parameter that a later request relies on
/// belongs in a `#[locked]` property.
#[derive(Debug)]
pub struct Page<C> {
    params: Map<String, Value>,
    failed: Option<String>,
    layout: Option<String>,
    data: ViewData,
    component: PhantomData<fn() -> C>,
}

impl<C: Component> Default for Page<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: Component> Page<C> {
    /// A page of `C` with its route's parameters, in the component's own layout or
    /// `LIVEWIRE_LAYOUT`: what [`page`] renders.
    #[must_use]
    pub fn new() -> Self {
        Self {
            params: Map::new(),
            failed: None,
            layout: None,
            data: ViewData::new(),
            component: PhantomData,
        }
    }

    /// Gives `mount`, or the public property of that name, a value. A model's parameter takes
    /// its route key.
    #[must_use]
    pub fn param(mut self, name: &str, value: impl Serialize) -> Self {
        match serde_json::to_value(value) {
            Ok(value) => {
                self.params.insert(name.to_owned(), value);
            }
            Err(error) => {
                self.failed.get_or_insert_with(|| {
                    format!("the `{name}` parameter can't be passed: {error}")
                });
            }
        }
        self
    }

    /// Renders the page in the view `layout`, which receives `data` beside the component's HTML
    /// as `slot` and the page title as `title`.
    #[must_use]
    pub fn layout(mut self, layout: impl Into<String>, data: impl IntoViewData) -> Self {
        self.layout = Some(layout.into());
        self.data = data.into_view_data();
        self
    }

    /// Mounts the component and renders the page.
    ///
    /// # Errors
    ///
    /// Fails when a parameter is neither one of `mount`'s nor a public property, or can't be
    /// serialized, with a `404` when a route parameter doesn't fit the type of its property or
    /// of its `mount` parameter, and as mounting and rendering the component and its layout
    /// fail.
    pub async fn render(self, request: Request) -> laravel::Result<Response> {
        let registration = Registry::get().of::<C>().ok_or_else(|| {
            laravel::Error::msg(format!(
                "`{}` isn't a registered component",
                std::any::type_name::<C>()
            ))
        })?;
        if let Some(failed) = self.failed {
            return Err(laravel::Error::msg(failed));
        }
        // A property goes by the name the browser knows, or by its field's name in Rust.
        let fields = C::__fields();
        let wire = |name: &str| crate::component::wire_name(fields, name).to_owned();
        let known = |name: &str| {
            C::info().mount_parameters.contains(&name)
                || C::properties()
                    .iter()
                    .any(|property| property.name == wire(name))
        };
        // A parameter that goes nowhere is a mistake worth hearing about: it may be the one
        // that says whose records the page shows...
        if let Some(unknown) = self.params.keys().find(|name| !known(name)) {
            return Err(laravel::Error::msg(format!(
                "`{unknown}` is neither a parameter of `mount` nor a public property of `{}`",
                C::name()
            )));
        }

        let mut props = Map::new();
        let mut route_params = Vec::new();
        let names = C::info()
            .mount_parameters
            .iter()
            .copied()
            .chain(C::properties().iter().map(|property| property.name))
            .chain(fields.iter().map(|(_, field)| *field));
        for name in names {
            // What the handler gives wins over the route's parameter, under either name...
            let given = self
                .params
                .keys()
                .any(|given| given == name || wire(given) == wire(name));
            if given || props.contains_key(name) {
                continue;
            }
            if let Some(value) = request.route(name) {
                props.insert(name.to_owned(), Value::String(value.to_owned()));
                route_params.push((name.to_owned(), value.to_owned()));
            }
        }
        props.extend(self.params);

        let (scope, own_scope) = match Scope::current() {
            Some(scope) => (scope, false),
            None => (Scope::new(false), true),
        };
        scope.set_request(Arc::new(request));
        let rendering = render(
            registration,
            props,
            route_params,
            self.layout,
            self.data,
            &scope,
        );
        let result = if own_scope {
            Arc::clone(&scope).run(rendering).await
        } else {
            rendering.await
        };
        match result {
            Ok(html) => Ok(Html::raw(html).into_response()),
            Err(error) => match redirect_of(&error) {
                Some(url) => Ok(Redirect::to(url).into_response()),
                None => Err(error),
            },
        }
    }
}

async fn render(
    registration: &'static Registration,
    props: Map<String, Value>,
    route_params: Vec<(String, String)>,
    layout: Option<String>,
    mut data: ViewData,
    scope: &Arc<Scope>,
) -> laravel::Result<String> {
    let config = LivewireConfig::current();
    let origin = Origin::of(scope);
    let mounted = lifecycle::mount(
        registration,
        props,
        Mounting {
            parent: None,
            origin: origin.clone(),
            route_params,
        },
        scope,
    )
    .await?;
    let layout = layout.unwrap_or_else(|| {
        registration
            .info()
            .layout
            .unwrap_or(&config.layout)
            .to_owned()
    });
    // The component's title wins over the layout data's; without either, `title` is null.
    if mounted.title.is_some() || data.get("title").is_none() {
        data.insert("title", mounted.title);
    }
    let view = laravel::view::view(layout, data).with_html("slot", Html::raw(mounted.html));
    scope.collect();
    let rendered = view.render();
    let pending = scope.collected();
    let (html, _, _) = lifecycle::resolve_children(
        rendered?.into_string(),
        pending,
        None,
        &Previous::default(),
        scope,
        &origin,
    )
    .await?;
    Ok(inject_assets(html, scope, &config))
}

/// A child component for HTML that Rust assembles, where no template calls `livewire()`: what
/// [`child`] starts.
#[derive(Debug, Clone)]
pub struct Child {
    name: String,
    key: Option<String>,
    params: Map<String, Value>,
    failed: Option<String>,
}

/// A child component named `name`, to place in HTML that a component's `render` method or a
/// computed property builds, or that a page's handler builds for its view. It mounts where its
/// [`html`](Child::html) is, as a `livewire()` call in a template does:
///
/// ```no_run
/// use laravel::view::{View, view};
/// use laravel_livewire::prelude::*;
///
/// #[derive(Default, Component)]
/// pub struct Dashboard {}
///
/// #[component]
/// impl Dashboard {
///     fn render(&mut self) -> laravel::Result<View> {
///         let mut widgets = String::new();
///         for (index, widget) in ["sales", "visitors"].into_iter().enumerate() {
///             let child = laravel_livewire::child("widget")
///                 .key(format!("widget-{index}"))
///                 .param("kind", widget)
///                 .html()?;
///             widgets.push_str(&format!("<section>{child}</section>"));
///         }
///         // The template shows it with `{{ widgets|safe }}`.
///         Ok(view("livewire.dashboard", laravel::view::data! { widgets }))
///     }
/// }
/// ```
#[must_use]
pub fn child(name: impl Into<String>) -> Child {
    Child {
        name: name.into(),
        key: None,
        params: Map::new(),
        failed: None,
    }
}

impl Child {
    /// The key the parent knows the child by, which every child in a loop needs.
    #[must_use]
    pub fn key(mut self, key: impl ToString) -> Self {
        self.key = Some(key.to_string());
        self
    }

    /// Gives the child's `mount`, or its public property of that name, a value.
    #[must_use]
    pub fn param(mut self, name: &str, value: impl Serialize) -> Self {
        match serde_json::to_value(value) {
            Ok(value) => {
                self.params.insert(name.to_owned(), value);
            }
            Err(error) => {
                self.failed.get_or_insert_with(|| {
                    format!("the `{name}` parameter can't be passed: {error}")
                });
            }
        }
        self
    }

    /// The place the child takes in the HTML: put the text where the child should be, as it is,
    /// without escaping it. Livewire mounts the child there once the surrounding component, or
    /// the page, has rendered.
    ///
    /// # Errors
    ///
    /// Fails outside a request that Livewire renders components for, inside a component that
    /// isn't rendering, as in an action, and when a parameter can't be serialized.
    pub fn html(self) -> laravel::Result<String> {
        if let Some(failed) = self.failed {
            return Err(laravel::Error::msg(failed));
        }
        let scope = Scope::current().ok_or_else(|| {
            laravel::Error::msg(
                "`child()` places components in routes of the `web` group, where Livewire's middleware runs",
            )
        })?;
        // Inside a component, the child belongs to what the component renders, so it can be
        // placed only while that happens: before, there is nothing to put it in...
        if let Some(frame) = crate::frame::Frame::current()
            && !frame.state().rendering
        {
            return Err(laravel::Error::msg(format!(
                "`child()` places a child while its parent renders: `{}` called it elsewhere, so call it in `render`, in the `rendering` hook or in a computed property",
                frame.name
            )));
        }
        Ok(scope.add_child(self.name, self.key, self.params))
    }
}

/// Adds Livewire's styles and script to a page that rendered a component without them.
pub(crate) fn inject_assets(page: String, scope: &Scope, config: &LivewireConfig) -> String {
    if !config.inject_assets || !scope.rendered_component() {
        return page;
    }
    let head = if scope.rendered_styles() {
        String::new()
    } else {
        crate::assets::styles()
    };
    let body = if scope.rendered_scripts() {
        String::new()
    } else {
        crate::assets::scripts()
    };
    if head.is_empty() && body.is_empty() {
        return page;
    }
    html::inject(&page, &head, &body).unwrap_or(page)
}
