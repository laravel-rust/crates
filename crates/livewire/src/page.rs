//! Full-page components, routed directly and rendered in a layout.

use std::sync::Arc;

use laravel::http::{IntoResponse, Redirect, Request, Response};
use laravel::view::Html;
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
    let registration = Registry::get().of::<C>().ok_or_else(|| {
        laravel::Error::msg(format!(
            "`{}` isn't a registered component",
            std::any::type_name::<C>()
        ))
    })?;
    let mut props = Map::new();
    let mut route_params = Vec::new();
    let names = C::info()
        .mount_parameters
        .iter()
        .copied()
        .chain(C::properties().iter().map(|property| property.name));
    for name in names {
        if let Some(value) = request.route(name) {
            props.insert(name.to_owned(), Value::String(value.to_owned()));
            route_params.push((name.to_owned(), value.to_owned()));
        }
    }

    let (scope, own_scope) = match Scope::current() {
        Some(scope) => (scope, false),
        None => (Scope::new(false), true),
    };
    scope.set_request(Arc::new(request));
    let rendering = render(registration, props, route_params, &scope);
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

async fn render(
    registration: &'static Registration,
    props: Map<String, Value>,
    route_params: Vec<(String, String)>,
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
    let layout = registration
        .info()
        .layout
        .unwrap_or(&config.layout)
        .to_owned();
    let view = laravel::view::view(layout, laravel::view::data! { title => mounted.title })
        .with_html("slot", Html::raw(mounted.html));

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
