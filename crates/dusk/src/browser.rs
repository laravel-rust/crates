//! The browser a test drives.

use std::future::{Future, IntoFuture};
use std::panic::Location;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use laravel::auth::Authenticatable;
use laravel::routing::RouteHandler;
use laravel::url::RouteParams;
use serde_json::Value;

use crate::console::ConsoleMessage;
use crate::error::Result;
use crate::page::{Component, Page};
use crate::run::Run;
use crate::scope::Scope;
use crate::steps::{Keyboard, Steps};
use crate::window::Window;

/// A Chrome window on your application, for one test.
///
/// Get one from [`ProvidesBrowser::browser`](crate::ProvidesBrowser::browser). Its step methods,
/// such as [`visit`](Self::visit), [`type_`](Self::type_), [`press`](Self::press) and the
/// assertions, start [`Steps`], which run when you `.await` them. Its other methods, such as
/// [`text`](Self::text) and [`script`](Self::script), read something from the page and give it
/// back when awaited.
///
/// When the test fails, each of its browsers saves a screenshot, its console log and the page's
/// source. Chrome closes when the browser is dropped.
#[derive(Clone)]
pub struct Browser {
    pub(crate) window: Arc<Window>,
    pub(crate) scope: Scope,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Browser")
            .field("index", &self.window.index)
            .field("url", &self.window.server.base_url().as_str())
            .finish_non_exhaustive()
    }
}

/// Something a [`Browser`] reads from the page, given back when awaited.
///
/// When it can't be read, such as when no element matches, the test panics with the line
/// that asked for it.
#[must_use = "a query does nothing until you `.await` it"]
pub struct Query<'a, T> {
    location: &'static Location<'static>,
    future: BoxFuture<'a, Result<T>>,
}

impl<T> std::fmt::Debug for Query<'_, T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Query")
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

impl<'a, T: Send + 'a> IntoFuture for Query<'a, T> {
    type Output = T;
    type IntoFuture = BoxFuture<'a, T>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            match self.future.await {
                Ok(value) => value,
                Err(error) => panic!("{error}\n\nat {}", self.location),
            }
        })
    }
}

impl Browser {
    /// Start an empty chain of [`Steps`].
    pub fn steps(&self) -> Steps<'_> {
        Steps::new(self)
    }

    /// The address the application is served at, such as `http://localhost:41237`. Paths that
    /// steps visit start there.
    #[must_use]
    pub fn base_url(&self) -> String {
        self.window
            .server
            .base_url()
            .as_str()
            .trim_end_matches('/')
            .to_owned()
    }

    /// Which of the test's browsers this is: 0 for the first, 1 for the second, and so on.
    #[must_use]
    pub fn index(&self) -> usize {
        self.window.index
    }

    fn run(&self) -> Run {
        Run::new(
            Arc::clone(&self.window),
            self.scope.clone(),
            Duration::from_secs(self.window.config.wait_seconds),
        )
    }

    #[track_caller]
    fn query<'a, T, F, Fut>(&'a self, read: F) -> Query<'a, T>
    where
        F: FnOnce(Run) -> Fut + Send + 'a,
        Fut: Future<Output = Result<T>> + Send + 'a,
    {
        let run = self.run();
        Query {
            location: Location::caller(),
            future: Box::pin(async move { read(run).await }),
        }
    }

    /// The visible text of the element `selector` matches.
    #[track_caller]
    pub fn text(&self, selector: impl Into<String>) -> Query<'_, String> {
        let selector = selector.into();
        self.query(move |run| async move {
            run.text_of(&selector)
                .await?
                .ok_or_else(|| run.missing(&selector))
        })
    }

    /// The value of the element `selector` matches.
    #[track_caller]
    pub fn value(&self, selector: impl Into<String>) -> Query<'_, String> {
        let selector = selector.into();
        self.query(move |run| async move {
            Ok(run.attribute(&selector, "value").await?.unwrap_or_default())
        })
    }

    /// The attribute `attribute` of the element `selector` matches, as WebDriver reads it:
    /// `"true"` or `None` for a boolean attribute, and the absolute URL for a link's `href`.
    #[track_caller]
    pub fn attribute(
        &self,
        selector: impl Into<String>,
        attribute: impl Into<String>,
    ) -> Query<'_, Option<String>> {
        let (selector, attribute) = (selector.into(), attribute.into());
        self.query(move |run| async move { run.attribute(&selector, &attribute).await })
    }

    /// What `field` holds: the value of an input or a text area, the text of anything else.
    #[track_caller]
    pub fn input_value(&self, field: impl Into<String>) -> Query<'_, String> {
        let field = field.into();
        self.query(move |run| async move { run.input_value(&field).await })
    }

    /// Whether the option with the value `value` is chosen in the select `field`.
    #[track_caller]
    pub fn selected(&self, field: impl Into<String>, value: impl Into<String>) -> Query<'_, bool> {
        let (field, value) = (field.into(), value.into());
        self.query(move |run| async move { run.is_selected(&field, &value).await })
    }

    /// Whether a visible link's text contains `text`.
    #[track_caller]
    pub fn see_link(&self, text: impl Into<String>) -> Query<'_, bool> {
        let text = text.into();
        self.query(move |run| async move { run.see_link(&text).await })
    }

    /// How many elements `selector` matches.
    #[track_caller]
    pub fn count(&self, selector: impl Into<String>) -> Query<'_, usize> {
        let selector = selector.into();
        self.query(move |run| async move { run.count(&selector).await })
    }

    /// Run `script` in the page as the body of a function, as WebDriver's "execute script"
    /// does, and give back what it returns. Use `return` for a value. A returned promise is
    /// awaited.
    #[track_caller]
    pub fn script(&self, script: impl Into<String>) -> Query<'_, Value> {
        let script = script.into();
        self.query(move |run| async move { run.script(&script).await })
    }

    /// The decrypted value of the encrypted cookie `name`.
    #[track_caller]
    pub fn cookie(&self, name: impl Into<String>) -> Query<'_, Option<String>> {
        let name = name.into();
        self.query(move |run| async move { run.cookie(&name, true).await })
    }

    /// The value of the cookie `name`, as it is.
    #[track_caller]
    pub fn plain_cookie(&self, name: impl Into<String>) -> Query<'_, Option<String>> {
        let name = name.into();
        self.query(move |run| async move { run.cookie(&name, false).await })
    }

    /// The address of the page.
    #[track_caller]
    pub fn url(&self) -> Query<'_, String> {
        self.query(|run| async move { run.top_url().await })
    }

    /// The page's title.
    #[track_caller]
    pub fn title(&self) -> Query<'_, String> {
        self.query(|run| async move {
            Ok(run
                .evaluate("document.title".to_owned())
                .await?
                .as_str()
                .unwrap_or_default()
                .to_owned())
        })
    }

    /// The page's HTML as it is now.
    #[track_caller]
    pub fn source(&self) -> Query<'_, String> {
        self.query(|run| async move { run.source().await })
    }

    /// The message of the JavaScript dialog that is open, if one is.
    #[must_use]
    pub fn dialog_message(&self) -> Option<String> {
        self.window.dialog().map(|dialog| dialog.message)
    }

    /// The console's messages so far, without the ones `ignore_console_messages` leaves out.
    #[must_use]
    pub fn console_log(&self) -> Vec<ConsoleMessage> {
        self.window.console()
    }

    /// Browse to the route of `handler`, with `params` as `laravel::url::route` takes them.
    #[track_caller]
    pub fn visit_route<H, T>(&self, handler: H, params: impl RouteParams) -> Steps<'_>
    where
        H: RouteHandler<T>,
    {
        self.steps().visit_route(handler, params)
    }

    /// Browse to `page`'s URL, then use its shortcuts and run its assertions.
    #[track_caller]
    pub fn visit_page(&self, page: impl Page) -> Steps<'_> {
        self.steps().visit_page(page)
    }

    /// Use `page`'s selector shortcuts from now on, and run its assertions.
    #[track_caller]
    pub fn on(&self, page: impl Page) -> Steps<'_> {
        self.steps().on(page)
    }

    /// Use `page`'s selector shortcuts from now on, without running its assertions.
    #[track_caller]
    pub fn on_without_assert(&self, page: impl Page) -> Steps<'_> {
        self.steps().on_without_assert(page)
    }

    /// Let the waits of the steps after this one wait up to `seconds`.
    pub fn max_wait(&self, seconds: u64) -> Steps<'_> {
        self.steps().max_wait(seconds)
    }

    /// Build steps with `steps`, such as a page's helper.
    pub fn tap<'a>(&'a self, steps: impl FnOnce(Steps<'a>) -> Steps<'a>) -> Steps<'a> {
        self.steps().tap(steps)
    }

    /// Run the steps `steps` adds within the element `selector` matches.
    pub fn within<'a>(
        &'a self,
        selector: impl Into<String>,
        steps: impl FnOnce(Steps<'a>) -> Steps<'a>,
    ) -> Steps<'a> {
        self.steps().within(selector, steps)
    }

    /// The same as [`within`](Self::within).
    pub fn with<'a>(
        &'a self,
        selector: impl Into<String>,
        steps: impl FnOnce(Steps<'a>) -> Steps<'a>,
    ) -> Steps<'a> {
        self.steps().with(selector, steps)
    }

    /// Run the steps `steps` adds within the element `selector` matches, from the page's body.
    pub fn elsewhere<'a>(
        &'a self,
        selector: impl Into<String>,
        steps: impl FnOnce(Steps<'a>) -> Steps<'a>,
    ) -> Steps<'a> {
        self.steps().elsewhere(selector, steps)
    }

    /// Wait for the element `selector` matches, from the page's body, then run `steps` within it.
    #[track_caller]
    pub fn elsewhere_when_available<'a>(
        &'a self,
        selector: impl Into<String>,
        steps: impl FnOnce(Steps<'a>) -> Steps<'a>,
    ) -> Steps<'a> {
        self.steps().elsewhere_when_available(selector, steps)
    }

    /// Wait for the element `selector` matches, then run `steps` within it.
    #[track_caller]
    pub fn when_available<'a>(
        &'a self,
        selector: impl Into<String>,
        steps: impl FnOnce(Steps<'a>) -> Steps<'a>,
    ) -> Steps<'a> {
        self.steps().when_available(selector, steps)
    }

    /// Run the steps `steps` adds inside the iframe `selector` matches.
    pub fn within_frame<'a>(
        &'a self,
        selector: impl Into<String>,
        steps: impl FnOnce(Steps<'a>) -> Steps<'a>,
    ) -> Steps<'a> {
        self.steps().within_frame(selector, steps)
    }

    /// Run `component`'s assertions, then the steps `steps` adds within the component.
    pub fn within_component<'a, C: Component>(
        &'a self,
        component: C,
        steps: impl FnOnce(Steps<'a>) -> Steps<'a>,
    ) -> Steps<'a> {
        self.steps().within_component(component, steps)
    }

    /// Choose the options with these values in the multiple select `field`, and no others.
    #[track_caller]
    pub fn select_many<I, S>(&self, field: impl Into<String>, values: I) -> Steps<'_>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.steps().select_many(field, values)
    }

    /// Send keys to the element `selector` matches, in Dusk's `{key}` syntax.
    #[track_caller]
    pub fn keys<I, S>(&self, selector: impl Into<String>, keys: I) -> Steps<'_>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.steps().keys(selector, keys)
    }

    /// Press, hold and type keys on whatever has the focus.
    #[track_caller]
    pub fn with_keyboard(&self, keyboard: impl FnOnce(Keyboard) -> Keyboard) -> Steps<'_> {
        self.steps().with_keyboard(keyboard)
    }

    /// Log `user` in, through a route Dusk adds while the application runs its tests.
    #[track_caller]
    pub fn login_as<U: Authenticatable>(&self, user: &U) -> Steps<'_> {
        self.steps().login_as(user)
    }

    /// Assert that the browser's user is logged in as `user`.
    #[track_caller]
    pub fn assert_authenticated_as<U: Authenticatable>(&self, user: &U) -> Steps<'_> {
        self.steps().assert_authenticated_as(user)
    }

    /// Wait until the browser is at the route of `handler` with `params`.
    #[track_caller]
    pub fn wait_for_route<H, T>(&self, handler: H, params: impl RouteParams) -> Steps<'_>
    where
        H: RouteHandler<T>,
    {
        self.steps().wait_for_route(handler, params)
    }

    /// Run the steps `steps` adds, then wait until the page has loaded again.
    #[track_caller]
    pub fn wait_for_reload<'a>(&'a self, steps: impl FnOnce(Steps<'a>) -> Steps<'a>) -> Steps<'a> {
        self.steps().wait_for_reload(steps)
    }

    /// Assert that the select `field` has options with all of these values.
    #[track_caller]
    pub fn assert_select_has_options<I, S>(&self, field: impl Into<String>, values: I) -> Steps<'_>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.steps().assert_select_has_options(field, values)
    }

    /// Assert that the select `field` has no option with any of these values.
    #[track_caller]
    pub fn assert_select_missing_options<I, S>(
        &self,
        field: impl Into<String>,
        values: I,
    ) -> Steps<'_>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.steps().assert_select_missing_options(field, values)
    }

    /// Assert that the browser is at the route of `handler` with `params`.
    #[track_caller]
    pub fn assert_route_is<H, T>(&self, handler: H, params: impl RouteParams) -> Steps<'_>
    where
        H: RouteHandler<T>,
    {
        self.steps().assert_route_is(handler, params)
    }
}

/// Step methods of [`Browser`] that start [`Steps`] with the step of the same name.
macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {
        impl Browser {
            $(
                #[doc = concat!("Start [`Steps`] with [`Steps::", stringify!($name), "`].")]
                #[track_caller]
                pub fn $name(&self, $($arg: $ty),*) -> Steps<'_> {
                    self.steps().$name($($arg),*)
                }
            )*
        }
    };
}

forward! {
    visit(url: impl Into<String>);
    blank();
    refresh();
    back();
    forward();
    resize(width: u32, height: u32);
    maximize();
    fit_content();
    move_to(x: i64, y: i64);
    scroll_into_view(selector: impl Into<String>);
    scroll_to(selector: impl Into<String>);
    screenshot(name: impl Into<String>);
    responsive_screenshots(name: impl Into<String>);
    screenshot_element(selector: impl Into<String>, name: impl Into<String>);
    store_console_log(name: impl Into<String>);
    store_source(name: impl Into<String>);
    disable_fit_on_failure();
    enable_fit_on_failure();
    pause(milliseconds: u64);
    pause_if(condition: bool, milliseconds: u64);
    pause_unless(condition: bool, milliseconds: u64);
    click(selector: impl Into<String>);
    click_link(text: impl Into<String>);
    click_link_in(text: impl Into<String>, element: impl Into<String>);
    click_at_point(x: i64, y: i64);
    click_at_xpath(expression: impl Into<String>);
    click_and_hold(selector: impl Into<String>);
    release_mouse();
    double_click(selector: impl Into<String>);
    right_click(selector: impl Into<String>);
    control_click(selector: impl Into<String>);
    click_when_enabled(selector: impl Into<String>);
    click_when_visible(selector: impl Into<String>);
    click_and_wait_for_reload(selector: impl Into<String>);
    mouseover(selector: impl Into<String>);
    move_mouse(x: i64, y: i64);
    drag(from: impl Into<String>, to: impl Into<String>);
    drag_offset(selector: impl Into<String>, x: i64, y: i64);
    drag_up(selector: impl Into<String>, offset: i64);
    drag_down(selector: impl Into<String>, offset: i64);
    drag_left(selector: impl Into<String>, offset: i64);
    drag_right(selector: impl Into<String>, offset: i64);
    set_value(selector: impl Into<String>, value: impl Into<String>);
    type_(field: impl Into<String>, value: impl Into<String>);
    type_slowly(field: impl Into<String>, value: impl Into<String>, pause: u64);
    append(field: impl Into<String>, value: impl Into<String>);
    append_slowly(field: impl Into<String>, value: impl Into<String>, pause: u64);
    clear(field: impl Into<String>);
    select(field: impl Into<String>, value: impl Into<String>);
    select_random(field: impl Into<String>);
    radio(field: impl Into<String>, value: impl Into<String>);
    check(field: impl Into<String>);
    check_value(field: impl Into<String>, value: impl Into<String>);
    uncheck(field: impl Into<String>);
    uncheck_value(field: impl Into<String>, value: impl Into<String>);
    attach(field: impl Into<String>, path: impl Into<String>);
    press(button: impl Into<String>);
    press_and_wait_for(button: impl Into<String>);
    accept_dialog();
    dismiss_dialog();
    type_in_dialog(text: impl Into<String>);
    run_script(script: impl Into<String>);
    add_cookie(name: impl Into<String>, value: impl Into<String>);
    add_plain_cookie(name: impl Into<String>, value: impl Into<String>);
    delete_cookie(name: impl Into<String>);
    logout();
    assert_authenticated();
    assert_guest();
    wait_for(selector: impl Into<String>);
    wait_until_present(selector: impl Into<String>);
    wait_until_missing(selector: impl Into<String>);
    wait_for_text(text: impl Into<String>);
    wait_until_missing_text(text: impl Into<String>);
    wait_for_text_in(selector: impl Into<String>, text: impl Into<String>);
    wait_for_link(text: impl Into<String>);
    wait_for_input(field: impl Into<String>);
    wait_for_location(path: impl Into<String>);
    wait_until_enabled(selector: impl Into<String>);
    wait_until_disabled(selector: impl Into<String>);
    wait_until(script: impl Into<String>);
    wait_for_dialog();
    wait_for_event(kind: impl Into<String>);
    wait_for_event_on(target: impl Into<String>, kind: impl Into<String>);
    assert_title(title: impl Into<String>);
    assert_title_contains(title: impl Into<String>);
    assert_see(text: impl Into<String>);
    assert_dont_see(text: impl Into<String>);
    assert_see_ignoring_case(text: impl Into<String>);
    assert_see_in(selector: impl Into<String>, text: impl Into<String>);
    assert_dont_see_in(selector: impl Into<String>, text: impl Into<String>);
    assert_see_anything_in(selector: impl Into<String>);
    assert_see_nothing_in(selector: impl Into<String>);
    assert_source_has(code: impl Into<String>);
    assert_source_missing(code: impl Into<String>);
    assert_see_link(text: impl Into<String>);
    assert_dont_see_link(text: impl Into<String>);
    assert_input_value(field: impl Into<String>, value: impl Into<String>);
    assert_input_value_is_not(field: impl Into<String>, value: impl Into<String>);
    assert_input_present(field: impl Into<String>);
    assert_input_missing(field: impl Into<String>);
    assert_checked(field: impl Into<String>);
    assert_not_checked(field: impl Into<String>);
    assert_indeterminate(field: impl Into<String>);
    assert_radio_selected(field: impl Into<String>, value: impl Into<String>);
    assert_radio_not_selected(field: impl Into<String>, value: impl Into<String>);
    assert_selected(field: impl Into<String>, value: impl Into<String>);
    assert_not_selected(field: impl Into<String>, value: impl Into<String>);
    assert_select_has_option(field: impl Into<String>, value: impl Into<String>);
    assert_select_missing_option(field: impl Into<String>, value: impl Into<String>);
    assert_value(selector: impl Into<String>, value: impl Into<String>);
    assert_value_is_not(selector: impl Into<String>, value: impl Into<String>);
    assert_attribute(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>);
    assert_attribute_missing(selector: impl Into<String>, attribute: impl Into<String>);
    assert_attribute_contains(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>);
    assert_attribute_doesnt_contain(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>);
    assert_aria_attribute(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>);
    assert_data_attribute(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>);
    assert_visible(selector: impl Into<String>);
    assert_present(selector: impl Into<String>);
    assert_not_present(selector: impl Into<String>);
    assert_missing(selector: impl Into<String>);
    assert_dialog_opened(message: impl Into<String>);
    assert_enabled(field: impl Into<String>);
    assert_disabled(field: impl Into<String>);
    assert_button_enabled(button: impl Into<String>);
    assert_button_disabled(button: impl Into<String>);
    assert_focused(field: impl Into<String>);
    assert_not_focused(field: impl Into<String>);
    assert_count(selector: impl Into<String>, count: usize);
    assert_script(expression: impl Into<String>, expected: impl Into<Value>);
    assert_url_is(url: impl Into<String>);
    assert_scheme_is(scheme: impl Into<String>);
    assert_scheme_is_not(scheme: impl Into<String>);
    assert_host_is(host: impl Into<String>);
    assert_host_is_not(host: impl Into<String>);
    assert_port_is(port: impl ToString);
    assert_port_is_not(port: impl ToString);
    assert_path_is(path: impl Into<String>);
    assert_path_is_not(path: impl Into<String>);
    assert_path_begins_with(path: impl Into<String>);
    assert_path_ends_with(path: impl Into<String>);
    assert_path_contains(path: impl Into<String>);
    assert_query_string_has(name: impl Into<String>);
    assert_query_string_has_value(name: impl Into<String>, value: impl Into<String>);
    assert_query_string_missing(name: impl Into<String>);
    assert_fragment_is(fragment: impl Into<String>);
    assert_fragment_begins_with(fragment: impl Into<String>);
    assert_fragment_is_not(fragment: impl Into<String>);
    assert_has_cookie(name: impl Into<String>);
    assert_has_plain_cookie(name: impl Into<String>);
    assert_cookie_missing(name: impl Into<String>);
    assert_plain_cookie_missing(name: impl Into<String>);
    assert_cookie_value(name: impl Into<String>, value: impl Into<String>);
    assert_plain_cookie_value(name: impl Into<String>, value: impl Into<String>);
    assert_no_console_errors();
    assert_console_logged(text: impl Into<String>);
}
