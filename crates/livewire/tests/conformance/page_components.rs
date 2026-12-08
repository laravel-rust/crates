//! `src/Features/SupportPageComponents/UnitTest.php`.
//!
//! PHP's `render()` may return a view with `->layout(..)`, `->layoutData(..)` and
//! `->response(..)`; in Rust a route's handler gives the layout and its data with `Page`, and
//! gets the response back. Blade's class and anonymous components, `@extends`, `<x-slot>` and
//! stacks have no MiniJinja counterpart.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::http::{Request, Response};
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::Page;
use laravel_livewire::prelude::*;

use crate::base;

fn routes(builder: ApplicationBuilder) -> Application {
    builder
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get(
                    "/conformance/page/configurable-layout",
                    laravel_livewire::page::<ConfigurableLayout>,
                );
                route.get("/conformance/page/custom-layout", custom_layout);
                route.get("/conformance/page/route-registration", route_registration);
                route.get("/conformance/page/custom-params", custom_params);
                route.get("/conformance/page/data-test", data_test);
                route.get(
                    "/conformance/page/alias",
                    laravel_livewire::page::<RouteRegistration>,
                );
                route.get(
                    "/conformance/page/title-attribute",
                    laravel_livewire::page::<TitleAttribute>,
                );
                route.get("/conformance/page/response", custom_response);
                route.get(
                    "/conformance/page/title-method",
                    laravel_livewire::page::<TitleMethod>,
                );
                route.get(
                    "/conformance/page/route-with-params/{myId}",
                    laravel_livewire::page::<RouteWithMountParameters>,
                );
            });
        })
        .create()
}

fn app() -> Application {
    routes(base())
}

fn baz_layout() -> Application {
    routes(base().with_env(
        "LIVEWIRE_LAYOUT",
        "layouts.conformance.app-with-baz-hardcoded",
    ))
}

fn show_name() -> View {
    view("livewire.conformance.page.show-name", data! {})
}

fn null_view() -> View {
    view("livewire.conformance.page.null-view", data! {})
}

#[derive(Debug, Component)]
pub struct ConfigurableLayout {
    pub name: String,
}

impl Default for ConfigurableLayout {
    fn default() -> Self {
        Self {
            name: "foo".to_owned(),
        }
    }
}

#[component(name = "conformance.page.configurable-layout")]
impl ConfigurableLayout {
    fn render(&self) -> View {
        show_name()
    }
}

#[laravel::test(app = app)]
async fn test_uses_standard_app_layout_by_default(app: Application) {
    app.get("/conformance/page/configurable-layout")
        .await
        .assert_ok()
        .assert_see("foo")
        .assert_dont_see("baz");
}

#[laravel::test(app = baz_layout)]
async fn test_can_configure_a_default_layout(app: Application) {
    app.get("/conformance/page/configurable-layout")
        .await
        .assert_ok()
        .assert_see("foo")
        .assert_see("baz");
}

#[derive(Debug, Default, Component)]
pub struct NullView {}

#[component(name = "conformance.page.null-view")]
impl NullView {
    fn render(&self) -> View {
        null_view()
    }
}

/// `view('null-view')->layout('layouts.app-with-bar', ['bar' => 'baz'])`.
async fn custom_layout(request: Request) -> laravel::Result<Response> {
    Page::<NullView>::new()
        .layout("layouts.conformance.app-with-bar", data! { bar => "baz" })
        .render(request)
        .await
}

#[laravel::test(app = app)]
async fn test_can_set_custom_layout(app: Application) {
    app.get("/conformance/page/custom-layout")
        .await
        .assert_ok()
        .assert_see("baz");
}

#[derive(Debug, Component)]
pub struct RouteRegistration {
    pub name: String,
}

impl Default for RouteRegistration {
    fn default() -> Self {
        Self {
            name: "bar".to_owned(),
        }
    }
}

#[component(name = "conformance.page.component-alias")]
impl RouteRegistration {
    fn render(&self) -> View {
        show_name()
    }
}

async fn route_registration(request: Request) -> laravel::Result<Response> {
    Page::<RouteRegistration>::new()
        .layout("layouts.conformance.app-with-bar", data! { bar => "baz" })
        .render(request)
        .await
}

#[laravel::test(app = app)]
async fn test_can_pass_parameters_to_a_layout_file(app: Application) {
    app.get("/conformance/page/route-registration")
        .await
        .assert_ok()
        .assert_see("baz");
}

/// `->layout('layouts.old-app')->layoutData(['customParam' => 'foo'])`.
async fn custom_params(request: Request) -> laravel::Result<Response> {
    Page::<NullView>::new()
        .layout(
            "layouts.conformance.old-app",
            data! { custom_param => "foo" },
        )
        .render(request)
        .await
}

#[laravel::test(app = app)]
async fn test_can_show_the_params(app: Application) {
    app.get("/conformance/page/custom-params")
        .await
        .assert_ok()
        .assert_see("foo");
}

/// `->layout('layouts.data-test')->layoutData(['title' => 'livewire'])`, for a component
/// without a title of its own.
async fn data_test(request: Request) -> laravel::Result<Response> {
    Page::<NullView>::new()
        .layout(
            "layouts.conformance.data-test",
            data! { title => "livewire" },
        )
        .render(request)
        .await
}

#[laravel::test(app = app)]
async fn test_can_show_params_with_custom_layout(app: Application) {
    app.get("/conformance/page/data-test")
        .await
        .assert_ok()
        .assert_see("livewire");
}

/// `Livewire::component('component-alias', ..)`: the page names the component by its name.
#[laravel::test(app = app)]
async fn test_component_uses_alias_instead_of_full_name_if_registered(app: Application) {
    app.get("/conformance/page/alias")
        .await
        .assert_ok()
        .assert_see("conformance.page.component-alias");
}

#[derive(Debug, Component)]
pub struct TitleAttribute {
    pub name: String,
}

impl Default for TitleAttribute {
    fn default() -> Self {
        Self {
            name: "bob".to_owned(),
        }
    }
}

#[component(
    name = "conformance.page.title-attribute",
    layout = "layouts.conformance.app-with-title",
    title = "some-title"
)]
impl TitleAttribute {
    fn render(&self) -> View {
        show_name()
    }
}

#[laravel::test(app = app)]
async fn test_can_configure_title_using_title_attribute(app: Application) {
    app.get("/conformance/page/title-attribute")
        .await
        .assert_ok()
        .assert_see("bob")
        .assert_see("some-title");
}

/// `->response(fn (Response $response) => $response->header('x-livewire', 'awesome'))`.
async fn custom_response(request: Request) -> laravel::Result<Response> {
    let response = Page::<NullView>::new().render(request).await?;
    Ok(response.with_header("x-livewire", "awesome"))
}

#[laravel::test(app = app)]
async fn test_can_modify_response(app: Application) {
    app.get("/conformance/page/response")
        .await
        .assert_ok()
        .assert_header("x-livewire", "awesome");
}

#[derive(Debug, Default, Component)]
pub struct TitleMethod {}

#[component(
    name = "conformance.page.title-method",
    layout = "layouts.conformance.app-with-title"
)]
impl TitleMethod {
    fn title(&self) -> String {
        "some-title".to_owned()
    }

    fn render(&self) -> View {
        null_view()
    }
}

/// `->title('some-title')` in `render()`: a `title` method.
#[laravel::test(app = app)]
async fn test_can_configure_title_in_render_method_and_layout_using_layout_attribute(
    app: Application,
) {
    app.get("/conformance/page/title-method")
        .await
        .assert_ok()
        .assert_see("some-title");
}

#[derive(Debug, Default, Component)]
#[livewire(rename_all = "camelCase")]
pub struct RouteWithMountParameters {
    pub my_id: String,
}

#[component(name = "conformance.page.route-with-mount-parameters")]
impl RouteWithMountParameters {
    fn mount(&mut self) {}

    fn render(&self) -> View {
        view("livewire.conformance.page.route-params", data! {})
    }
}

#[laravel::test(app = app)]
async fn test_can_access_route_parameters_with_mount_method(app: Application) {
    app.get("/conformance/page/route-with-params/123")
        .await
        .assert_ok()
        .assert_see("123");
}
