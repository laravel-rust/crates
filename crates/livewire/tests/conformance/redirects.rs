//! `src/Features/SupportRedirects/UnitTest.php`.
//!
//! PHP lets an action return a redirect response; in Rust an action calls `self.redirect(..)`,
//! with the URL of a route from `laravel::url::route`. PHP's flash tests share one session in one
//! process; over HTTP, their counterpart is the data flashed by the request that renders or updates
//! the component, which the next request reads.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::Request;
use laravel::routing::Params;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::Livewire;
use laravel_livewire::prelude::*;
use serde_json::json;

use crate::{base, component, snapshot_attributes, update};

fn routes(builder: ApplicationBuilder) -> Application {
    builder
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/foo", foo_route);
                route.get(
                    "/conformance/redirects/test",
                    laravel_livewire::page::<TriggersRedirectStub>,
                );
                route.get("/conformance/redirects/session/{key}", session_value);
                route.get("/conformance/redirects/flash-page", flash_page);
                route.get("/conformance/redirects/flash-page-two", flash_page_two);
            });
        })
        .create()
}

fn app() -> Application {
    routes(base())
}

fn render_on_redirect() -> Application {
    routes(base().with_env("LIVEWIRE_RENDER_ON_REDIRECT", "true"))
}

/// The named route `foo` of PHP's tests.
async fn foo_route() -> &'static str {
    "foo"
}

/// What the session holds under `key` for this request.
async fn session_value(Params(key): Params<String>, request: Request) -> laravel::Result<String> {
    Ok(request
        .session()?
        .get::<String>(&key)
        .unwrap_or_else(|| "(nothing)".to_owned()))
}

/// `session()->flash('foo', 'bar')`, then a page that shows a component.
async fn flash_page(request: Request) -> laravel::Result<View> {
    request.session()?.flash("foo", "bar");
    Ok(view("livewire.conformance.redirects.page", data! {}))
}

async fn flash_page_two(request: Request) -> laravel::Result<View> {
    request.session()?.flash("foo", "bar");
    Ok(view("livewire.conformance.redirects.page-two", data! {}))
}

fn null_view() -> View {
    view("livewire.conformance.redirects.shows-foo", data! {})
}

#[derive(Debug, Default, Component)]
pub struct TriggersRedirectStub {}

#[component(name = "conformance.redirects.triggers-redirect")]
impl TriggersRedirectStub {
    #[action]
    fn trigger_redirect(&self) {
        self.redirect("/local");
    }

    /// `redirectRoute('foo')`.
    #[action]
    fn trigger_redirect_route(&self) -> laravel::Result<()> {
        self.redirect(laravel::url::route(foo_route, ())?);
        Ok(())
    }

    /// `redirect('foo')->with('success', 'livewire-is-awesome')`.
    #[action]
    fn trigger_redirect_helper_using_key_value_with(&self) {
        self.flash("success", "livewire-is-awesome");
        self.redirect("/foo");
    }

    fn render(&self) -> View {
        null_view()
    }
}

#[laravel::test(app = app)]
async fn test_standard_redirect(app: Application) {
    let mut component = Livewire::test::<TriggersRedirectStub>(&app).await;
    component.call("trigger_redirect", ()).await;
    assert_eq!(component.effects()["redirect"], "/local");
}

#[laravel::test(app = app)]
async fn test_route_redirect(app: Application) {
    let mut component = Livewire::test::<TriggersRedirectStub>(&app).await;
    component.call("trigger_redirect_route", ()).await;
    assert_eq!(component.effects()["redirect"], "http://localhost/foo");
}

#[derive(Debug, Default, Component)]
pub struct RedirectsToAComponent {}

#[component(name = "conformance.redirects.redirects-to-a-component")]
impl RedirectsToAComponent {
    /// `redirect(TriggersRedirectStub::class)`: the URL of the route that shows that component.
    #[action]
    fn trigger_redirect(&self) -> laravel::Result<()> {
        self.redirect(laravel::url::route(
            laravel_livewire::page::<TriggersRedirectStub>,
            (),
        )?);
        Ok(())
    }

    fn render(&self) -> View {
        null_view()
    }
}

#[laravel::test(app = app)]
async fn test_can_redirect_to_other_component_from_redirect_method(app: Application) {
    Livewire::test::<RedirectsToAComponent>(&app)
        .await
        .call("trigger_redirect", ())
        .await
        .assert_redirect("/conformance/redirects/test");
}

/// Also `test_redirect_helper_using_array_with`: `with([..])` flashes the same way.
#[laravel::test(app = app)]
async fn test_redirect_helper_using_key_value_with(app: Application) {
    let mut component = Livewire::test::<TriggersRedirectStub>(&app).await;
    component
        .call("trigger_redirect_helper_using_key_value_with", ())
        .await;
    assert_eq!(component.effects()["redirect"], "/foo");
    app.get("/conformance/redirects/session/success")
        .with_cookies_from(component.response().unwrap())
        .await
        .assert_ok()
        .assert_see("livewire-is-awesome");
}

#[derive(Debug, Default, Component)]
pub struct SkipsRenderOnRedirect {}

#[component(name = "conformance.redirects.skips-render-on-redirect")]
impl SkipsRenderOnRedirect {
    #[action]
    fn trigger_redirect(&self) {
        self.redirect("/local");
    }

    fn render(&self) -> View {
        view("livewire.conformance.redirects.render-has-run", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_skip_render_on_redirect_by_default(app: Application) {
    let mut component = Livewire::test::<SkipsRenderOnRedirect>(&app).await;
    component.call("trigger_redirect", ()).await;
    assert_eq!(component.effects()["redirect"], "/local");
    assert!(component.effects().get("html").is_none());
}

#[laravel::test(app = render_on_redirect)]
async fn test_dont_skip_render_on_redirect_if_config_set(app: Application) {
    let mut component = Livewire::test::<SkipsRenderOnRedirect>(&app).await;
    component.call("trigger_redirect", ()).await;
    assert_eq!(component.effects()["redirect"], "/local");
    assert!(component.html().contains("Render has run"));
    assert!(component.effects().get("html").is_some());
}

#[derive(Debug, Default, Component)]
pub struct RenderOnRedirectWithSkipRenderMethod {}

#[component(name = "conformance.redirects.render-on-redirect-with-skip-render")]
impl RenderOnRedirectWithSkipRenderMethod {
    #[action]
    fn trigger_redirect(&self) {
        self.skip_render();
        self.redirect("/local");
    }

    fn render(&self) -> View {
        view("livewire.conformance.redirects.render-has-run", data! {})
    }
}

#[laravel::test(app = render_on_redirect)]
async fn test_manually_override_dont_skip_render_on_redirect_using_skip_render_method(
    app: Application,
) {
    let mut component = Livewire::test::<RenderOnRedirectWithSkipRenderMethod>(&app).await;
    component.call("trigger_redirect", ()).await;
    assert_eq!(component.effects()["redirect"], "/local");
    assert!(component.effects().get("html").is_none());
}

/// Shows what the session flashed under `foo`, and flashes it itself without a redirect.
#[derive(Debug, Default, Component)]
pub struct ShowsFlash {}

#[component(name = "conformance.redirects.shows-flash")]
impl ShowsFlash {
    #[action]
    fn flash_foo(&self) {
        self.flash("foo", "bar");
    }

    fn render(&self) -> View {
        null_view()
    }
}

async fn session_foo(app: &Application, cookies: &TestResponse) -> String {
    app.get("/conformance/redirects/session/foo")
        .with_cookies_from(cookies)
        .await
        .text()
}

/// A page that a handler renders after flashing `foo` shows a component: the next request still
/// has `foo`, as it would after any page.
#[laravel::test(app = app)]
async fn test_flash_data_is_available_after_render(app: Application) {
    let page = app.get("/conformance/redirects/flash-page").await;
    page.assert_ok().assert_see("bar");
    assert_eq!(session_foo(&app, &page).await, "bar");
}

/// An update of the page's component without a redirect: `foo` is gone after it, and so is what
/// the component flashed itself, which its own render showed.
#[laravel::test(app = app)]
async fn test_flash_data_is_unavailable_after_subsequent_requests(app: Application) {
    let page = app.get("/conformance/redirects/flash-page").await;
    page.assert_ok();
    let snapshot = snapshot_attributes(&page.text()).remove(0);
    let response = update(
        &app,
        &page,
        vec![component(&snapshot, json!({}), json!([]))],
    )
    .await;
    response.assert_ok();
    assert_eq!(session_foo(&app, &response).await, "(nothing)");

    let mut component = Livewire::test::<ShowsFlash>(&app).await;
    component.call("flash_foo", ()).await.assert_see("bar");
    assert_eq!(
        session_foo(&app, component.response().unwrap()).await,
        "(nothing)"
    );
}

#[laravel::test(app = app)]
async fn test_flash_data_is_available_after_render_of_multiple_components(app: Application) {
    let page = app.get("/conformance/redirects/flash-page-two").await;
    page.assert_ok();
    let snapshots = snapshot_attributes(&page.text());
    assert_eq!(snapshots.len(), 2);
    assert_eq!(session_foo(&app, &page).await, "bar");

    let page = app.get("/conformance/redirects/flash-page-two").await;
    let snapshots = snapshot_attributes(&page.text());
    let response = update(
        &app,
        &page,
        vec![component(&snapshots[0], json!({}), json!([]))],
    )
    .await;
    response.assert_ok();
    assert_eq!(session_foo(&app, &response).await, "(nothing)");
}
