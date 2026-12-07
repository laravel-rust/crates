//! Steps: what a test asks a browser to do, run in order when awaited.

use std::future::{Future, IntoFuture};
use std::panic::Location;
use std::time::Duration;

use futures::future::BoxFuture;
use laravel::auth::Authenticatable;
use laravel::routing::RouteHandler;
use laravel::url::RouteParams;
use serde_json::Value;

use crate::actions::KeyboardAction;
use crate::auth;
use crate::browser::Browser;
use crate::error::{Error, Result};
use crate::page::{Component, Page};
use crate::run::{Button, Run};
use crate::scope::Scope;

type Step<'a> = Box<dyn FnOnce(Run) -> BoxFuture<'a, Result<()>> + Send + 'a>;

struct Entry<'a> {
    location: &'static Location<'static>,
    scope: Scope,
    wait: Option<Duration>,
    step: Step<'a>,
}

/// Steps for a [`Browser`], run one after another when you `.await` them.
///
/// Every step method of [`Browser`] starts `Steps`, and every method of `Steps` adds one, so a
/// test reads as Dusk's chains do:
///
/// ```no_run
/// # async fn test(browser: laravel_dusk::Browser) {
/// browser
///     .visit("/login")
///     .type_("email", "taylor@laravel.com")
///     .type_("password", "password")
///     .press("Log in")
///     .assert_path_is("/home")
///     .await;
/// # }
/// ```
///
/// Nothing happens until the steps are awaited. When a step fails, the test panics with what
/// went wrong and the line of your test that added the step.
#[must_use = "steps do nothing until you `.await` them"]
pub struct Steps<'a> {
    browser: &'a Browser,
    scope: Scope,
    wait: Option<Duration>,
    entries: Vec<Entry<'a>>,
}

impl std::fmt::Debug for Steps<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Steps")
            .field("steps", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl<'a> IntoFuture for Steps<'a> {
    type Output = &'a Browser;
    type IntoFuture = BoxFuture<'a, &'a Browser>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let default = Duration::from_secs(self.browser.window.config.wait_seconds);
            for entry in self.entries {
                let run = Run::new(
                    std::sync::Arc::clone(&self.browser.window),
                    entry.scope,
                    entry.wait.unwrap_or(default),
                );
                if let Err(error) = (entry.step)(run).await {
                    panic!("{error}\n\nat {}", entry.location);
                }
            }
            self.browser
        })
    }
}

/// The path, query and fragment of a URL the application built.
fn path_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(url) => {
            let mut path = url.path().to_owned();
            if let Some(query) = url.query() {
                path.push('?');
                path.push_str(query);
            }
            if let Some(fragment) = url.fragment() {
                path.push('#');
                path.push_str(fragment);
            }
            path
        }
        Err(_) => url.to_owned(),
    }
}

/// The path of the route `handler` with `params`, as `laravel::url::route` builds it.
fn route_path<H, T>(handler: H, params: impl RouteParams) -> Result<String>
where
    H: RouteHandler<T>,
{
    laravel::url::route(handler, params)
        .map(|url| path_of(&url))
        .map_err(|error| Error::failed(format!("The route's URL couldn't be built: {error}.")))
}

impl<'a> Steps<'a> {
    pub(crate) fn new(browser: &'a Browser) -> Self {
        Self {
            browser,
            scope: browser.scope.clone(),
            wait: None,
            entries: Vec::new(),
        }
    }

    /// Add a step.
    #[track_caller]
    fn push<F, Fut>(mut self, step: F) -> Self
    where
        F: FnOnce(Run) -> Fut + Send + 'a,
        Fut: Future<Output = Result<()>> + Send + 'a,
    {
        self.entries.push(Entry {
            location: Location::caller(),
            scope: self.scope.clone(),
            wait: self.wait,
            step: Box::new(move |run| Box::pin(step(run))),
        });
        self
    }

    /// Add a step that fails with `error` when it runs.
    #[track_caller]
    fn fail(self, error: Error) -> Self {
        self.push(move |_| async move { Err(error) })
    }

    /// Add the steps `steps` builds, in `scope`.
    fn nest(mut self, scope: Scope, steps: impl FnOnce(Self) -> Self) -> Self {
        let inner = steps(Self {
            browser: self.browser,
            scope,
            wait: self.wait,
            entries: Vec::new(),
        });
        self.entries.extend(inner.entries);
        self
    }

    // Navigation

    /// Browse to `url`. A path opens on the application Dusk serves, and a whole URL as it is.
    /// The step waits until the page has loaded.
    #[track_caller]
    pub fn visit(self, url: impl Into<String>) -> Self {
        let url = url.into();
        self.push(move |run| async move { run.visit(&url).await })
    }

    /// Browse to the route of `handler`, with `params` as `laravel::url::route` takes them.
    #[track_caller]
    pub fn visit_route<H, T>(self, handler: H, params: impl RouteParams) -> Self
    where
        H: RouteHandler<T>,
    {
        match route_path(handler, params) {
            Ok(path) => self.visit(path),
            Err(error) => self.fail(error),
        }
    }

    /// Browse to `page`'s URL, then use its shortcuts and run its assertions, as [`on`](Self::on) does.
    #[track_caller]
    pub fn visit_page(self, page: impl Page) -> Self {
        let url = page.url();
        self.visit(url).on(page)
    }

    /// Use `page`'s selector shortcuts from now on, and run its assertions.
    #[track_caller]
    pub fn on(self, page: impl Page) -> Self {
        let elements: Vec<(String, String)> = page
            .elements()
            .iter()
            .map(|(name, selector)| ((*name).to_owned(), (*selector).to_owned()))
            .collect();
        let steps = self.push(move |run| async move {
            run.window.settings().page_elements = elements;
            Ok(())
        });
        page.assert(steps)
    }

    /// Use `page`'s selector shortcuts from now on, without running its assertions.
    #[track_caller]
    pub fn on_without_assert(self, page: impl Page) -> Self {
        let elements: Vec<(String, String)> = page
            .elements()
            .iter()
            .map(|(name, selector)| ((*name).to_owned(), (*selector).to_owned()))
            .collect();
        self.push(move |run| async move {
            run.window.settings().page_elements = elements;
            Ok(())
        })
    }

    /// Browse to `about:blank`.
    #[track_caller]
    pub fn blank(self) -> Self {
        self.push(|run| async move { run.navigate("about:blank").await })
    }

    /// Load the page again.
    #[track_caller]
    pub fn refresh(self) -> Self {
        self.push(|run| async move { run.reload().await })
    }

    /// Go back to the previous page.
    #[track_caller]
    pub fn back(self) -> Self {
        self.push(|run| async move { run.history(-1).await })
    }

    /// Go forward to the next page.
    #[track_caller]
    pub fn forward(self) -> Self {
        self.push(|run| async move { run.history(1).await })
    }

    // The window

    /// Give the window this size, browser toolbar included.
    #[track_caller]
    pub fn resize(self, width: u32, height: u32) -> Self {
        self.push(move |run| async move { run.resize(width, height).await })
    }

    /// Maximize the window.
    #[track_caller]
    pub fn maximize(self) -> Self {
        self.push(|run| async move { run.maximize().await })
    }

    /// Make the window as large as the page, so all of it shows.
    #[track_caller]
    pub fn fit_content(self) -> Self {
        self.push(|run| async move { run.fit_content().await })
    }

    /// Move the window to `x` and `y` on the screen. Dusk calls this `move`.
    #[track_caller]
    pub fn move_to(self, x: i64, y: i64) -> Self {
        self.push(move |run| async move { run.move_window(x, y).await })
    }

    /// Scroll the element `selector` matches into view.
    #[track_caller]
    pub fn scroll_into_view(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.scroll_into_view(&selector).await })
    }

    /// Scroll the page so the element `selector` matches is at the top.
    #[track_caller]
    pub fn scroll_to(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.scroll_to(&selector).await })
    }

    /// Save a screenshot of the window as `{name}.png` in the screenshots directory. `name` may
    /// contain directories, as in `checkout/cart`.
    #[track_caller]
    pub fn screenshot(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.push(move |run| async move { run.screenshot(&name).await })
    }

    /// Save a screenshot at each of the configured responsive sizes, as `{name}-xs.png`,
    /// `{name}-sm.png` and so on. A name that ends with `/` is a directory of them.
    #[track_caller]
    pub fn responsive_screenshots(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.push(move |run| async move { run.responsive_screenshots(&name).await })
    }

    /// Save a screenshot of the element `selector` matches.
    #[track_caller]
    pub fn screenshot_element(self, selector: impl Into<String>, name: impl Into<String>) -> Self {
        let (selector, name) = (selector.into(), name.into());
        self.push(move |run| async move { run.screenshot_element(&selector, &name).await })
    }

    /// Save the console's messages so far as `{name}.log` in the console directory, when there
    /// are any.
    #[track_caller]
    pub fn store_console_log(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.push(move |run| async move { run.store_console_log(&name) })
    }

    /// Save the page's HTML as `{name}.txt` in the source directory.
    #[track_caller]
    pub fn store_source(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.push(move |run| async move { run.store_source(&name).await })
    }

    /// Take the screenshot of a failure at the size of the window, not of the whole page.
    #[track_caller]
    pub fn disable_fit_on_failure(self) -> Self {
        self.push(|run| async move {
            run.window.settings().fit_on_failure = false;
            Ok(())
        })
    }

    /// Take the screenshot of a failure of the whole page. This is the default.
    #[track_caller]
    pub fn enable_fit_on_failure(self) -> Self {
        self.push(|run| async move {
            run.window.settings().fit_on_failure = true;
            Ok(())
        })
    }

    /// Wait `milliseconds`.
    #[track_caller]
    pub fn pause(self, milliseconds: u64) -> Self {
        self.push(move |_| async move {
            tokio::time::sleep(Duration::from_millis(milliseconds)).await;
            Ok(())
        })
    }

    /// Wait `milliseconds` when `condition` holds.
    #[track_caller]
    pub fn pause_if(self, condition: bool, milliseconds: u64) -> Self {
        if condition {
            self.pause(milliseconds)
        } else {
            self
        }
    }

    /// Wait `milliseconds` unless `condition` holds.
    #[track_caller]
    pub fn pause_unless(self, condition: bool, milliseconds: u64) -> Self {
        self.pause_if(!condition, milliseconds)
    }

    /// Let the waits of the steps after this one wait up to `seconds` instead of
    /// `DUSK_WAIT_SECONDS`.
    pub fn max_wait(mut self, seconds: u64) -> Self {
        self.wait = Some(Duration::from_secs(seconds));
        self
    }

    /// Build more steps with `steps`, such as a page's helper, and carry on.
    pub fn tap(self, steps: impl FnOnce(Self) -> Self) -> Self {
        steps(self)
    }

    // Scopes

    /// Run the steps `steps` adds within the element `selector` matches: their selectors look
    /// only inside it.
    pub fn within(self, selector: impl Into<String>, steps: impl FnOnce(Self) -> Self) -> Self {
        let scope = self.scope.within(&selector.into());
        self.nest(scope, steps)
    }

    /// The same as [`within`](Self::within).
    pub fn with(self, selector: impl Into<String>, steps: impl FnOnce(Self) -> Self) -> Self {
        self.within(selector, steps)
    }

    /// Run the steps `steps` adds within the element `selector` matches, starting from the
    /// page's body rather than from the current scope.
    pub fn elsewhere(self, selector: impl Into<String>, steps: impl FnOnce(Self) -> Self) -> Self {
        let scope = self.scope.elsewhere(&selector.into());
        self.nest(scope, steps)
    }

    /// Wait for the element `selector` matches, from the page's body, then run `steps` within it.
    #[track_caller]
    pub fn elsewhere_when_available(
        self,
        selector: impl Into<String>,
        steps: impl FnOnce(Self) -> Self,
    ) -> Self {
        let selector = selector.into();
        self.elsewhere("", move |body| body.when_available(selector, steps))
    }

    /// Wait for the element `selector` matches, then run `steps` within it.
    #[track_caller]
    pub fn when_available(
        self,
        selector: impl Into<String>,
        steps: impl FnOnce(Self) -> Self,
    ) -> Self {
        let selector = selector.into();
        self.wait_for(selector.clone()).within(selector, steps)
    }

    /// Run the steps `steps` adds inside the iframe `selector` matches, at the iframe's body.
    pub fn within_frame(
        self,
        selector: impl Into<String>,
        steps: impl FnOnce(Self) -> Self,
    ) -> Self {
        let scope = self.scope.frame(&selector.into());
        self.nest(scope, steps)
    }

    /// Run `component`'s assertions, then the steps `steps` adds within the component's
    /// element, with its shortcuts.
    pub fn within_component<C: Component>(
        self,
        component: C,
        steps: impl FnOnce(Self) -> Self,
    ) -> Self {
        let elements: Vec<(String, String)> = component
            .elements()
            .iter()
            .map(|(name, selector)| ((*name).to_owned(), (*selector).to_owned()))
            .collect();
        let selector = component.selector();
        let checking = self.scope.component("", elements.clone());
        let scope = self.scope.component(&selector, elements);
        let steps_so_far = self.nest(checking, |steps| component.assert(steps));
        steps_so_far.nest(scope, steps)
    }

    // The mouse

    /// Click the first element `selector` matches that can be clicked.
    #[track_caller]
    pub fn click(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.click(&selector).await })
    }

    /// Click the visible link whose text contains `text`.
    #[track_caller]
    pub fn click_link(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.push(move |run| async move { run.click_link(&text, "a").await })
    }

    /// Click the visible element of `element`'s kind, such as `button`, whose text contains
    /// `text`.
    #[track_caller]
    pub fn click_link_in(self, text: impl Into<String>, element: impl Into<String>) -> Self {
        let (text, element) = (text.into(), element.into());
        self.push(move |run| async move { run.click_link(&text, &element).await })
    }

    /// Click the point `x`, `y` of the window.
    #[track_caller]
    pub fn click_at_point(self, x: i64, y: i64) -> Self {
        #[expect(clippy::cast_precision_loss, reason = "a point in a window is small")]
        let (x, y) = (x as f64, y as f64);
        self.push(move |run| async move { run.click_at_point(x, y).await })
    }

    /// Click the element the XPath `expression` finds.
    #[track_caller]
    pub fn click_at_xpath(self, expression: impl Into<String>) -> Self {
        let expression = expression.into();
        self.push(move |run| async move { run.click_at_xpath(&expression).await })
    }

    /// Press the mouse button on the element `selector` matches, and keep it down.
    #[track_caller]
    pub fn click_and_hold(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.click_and_hold(Some(&selector)).await })
    }

    /// Let go of the mouse button.
    #[track_caller]
    pub fn release_mouse(self) -> Self {
        self.push(|run| async move { run.release_mouse().await })
    }

    /// Double-click the element `selector` matches.
    #[track_caller]
    pub fn double_click(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(
            move |run| async move { run.click_with(Some(&selector), Button::Left, 2, 0).await },
        )
    }

    /// Right-click the element `selector` matches.
    #[track_caller]
    pub fn right_click(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(
            move |run| async move { run.click_with(Some(&selector), Button::Right, 1, 0).await },
        )
    }

    /// Click the element `selector` matches with Control held, or Command on a Mac.
    #[track_caller]
    pub fn control_click(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        let modifier = if cfg!(target_os = "macos") {
            crate::keys::META
        } else {
            crate::keys::CONTROL
        };
        self.push(move |run| async move {
            run.click_with(Some(&selector), Button::Left, 1, modifier)
                .await
        })
    }

    /// Wait until the element `selector` matches is enabled, then click it.
    #[track_caller]
    pub fn click_when_enabled(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.wait_until_enabled(selector.clone()).click(selector)
    }

    /// Wait until the element `selector` matches is visible, then click it.
    #[track_caller]
    pub fn click_when_visible(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.wait_for(selector.clone()).click(selector)
    }

    /// Click the element `selector` matches, then wait for the page to load again.
    #[track_caller]
    pub fn click_and_wait_for_reload(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.wait_for_reload(move |steps| steps.click(selector))
    }

    /// Move the mouse over the element `selector` matches.
    #[track_caller]
    pub fn mouseover(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.mouseover(&selector).await })
    }

    /// Move the mouse by `x` and `y` from where it is.
    #[track_caller]
    pub fn move_mouse(self, x: i64, y: i64) -> Self {
        #[expect(clippy::cast_precision_loss, reason = "an offset in a window is small")]
        let (x, y) = (x as f64, y as f64);
        self.push(move |run| async move { run.move_mouse_by(x, y).await })
    }

    /// Drag the element `from` matches onto the element `to` matches, with the mouse.
    #[track_caller]
    pub fn drag(self, from: impl Into<String>, to: impl Into<String>) -> Self {
        let (from, to) = (from.into(), to.into());
        self.push(move |run| async move { run.drag(&from, &to).await })
    }

    /// Drag the element `selector` matches by `x` and `y`.
    #[track_caller]
    pub fn drag_offset(self, selector: impl Into<String>, x: i64, y: i64) -> Self {
        let selector = selector.into();
        #[expect(clippy::cast_precision_loss, reason = "an offset in a window is small")]
        let (x, y) = (x as f64, y as f64);
        self.push(move |run| async move { run.drag_offset(&selector, x, y).await })
    }

    /// Drag the element `selector` matches up by `offset`.
    #[track_caller]
    pub fn drag_up(self, selector: impl Into<String>, offset: i64) -> Self {
        self.drag_offset(selector, 0, -offset)
    }

    /// Drag the element `selector` matches down by `offset`.
    #[track_caller]
    pub fn drag_down(self, selector: impl Into<String>, offset: i64) -> Self {
        self.drag_offset(selector, 0, offset)
    }

    /// Drag the element `selector` matches left by `offset`.
    #[track_caller]
    pub fn drag_left(self, selector: impl Into<String>, offset: i64) -> Self {
        self.drag_offset(selector, -offset, 0)
    }

    /// Drag the element `selector` matches right by `offset`.
    #[track_caller]
    pub fn drag_right(self, selector: impl Into<String>, offset: i64) -> Self {
        self.drag_offset(selector, offset, 0)
    }

    // Forms

    /// Set the value of the element `selector` matches directly, without typing and without
    /// events, as Dusk's `value($selector, $value)` does.
    #[track_caller]
    pub fn set_value(self, selector: impl Into<String>, value: impl Into<String>) -> Self {
        let (selector, value) = (selector.into(), value.into());
        self.push(move |run| async move { run.set_value(&selector, &value).await })
    }

    /// Clear `field` and type `value` in it. `field` is a field's name, or a selector.
    #[track_caller]
    pub fn type_(self, field: impl Into<String>, value: impl Into<String>) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move { run.type_in(&field, &value, true, None).await })
    }

    /// Clear `field` and type `value` in it a key at a time, `pause` milliseconds apart.
    #[track_caller]
    pub fn type_slowly(
        self,
        field: impl Into<String>,
        value: impl Into<String>,
        pause: u64,
    ) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move {
            run.type_in(&field, &value, true, Some(Duration::from_millis(pause)))
                .await
        })
    }

    /// Type `value` in `field` after what it holds.
    #[track_caller]
    pub fn append(self, field: impl Into<String>, value: impl Into<String>) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move { run.type_in(&field, &value, false, None).await })
    }

    /// Type `value` in `field` after what it holds, a key at a time, `pause` milliseconds apart.
    #[track_caller]
    pub fn append_slowly(
        self,
        field: impl Into<String>,
        value: impl Into<String>,
        pause: u64,
    ) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move {
            run.type_in(&field, &value, false, Some(Duration::from_millis(pause)))
                .await
        })
    }

    /// Clear `field`.
    #[track_caller]
    pub fn clear(self, field: impl Into<String>) -> Self {
        let field = field.into();
        self.push(move |run| async move { run.clear(&field).await })
    }

    /// Choose the option with the value `value` in the select `field`.
    #[track_caller]
    pub fn select(self, field: impl Into<String>, value: impl Into<String>) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move { run.select(&field, Some(vec![value])).await })
    }

    /// Choose the options with these values in the multiple select `field`, and no others.
    #[track_caller]
    pub fn select_many<I, S>(self, field: impl Into<String>, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let field = field.into();
        let values: Vec<String> = values.into_iter().map(Into::into).collect();
        self.push(move |run| async move { run.select(&field, Some(values)).await })
    }

    /// Choose any enabled option of the select `field`.
    #[track_caller]
    pub fn select_random(self, field: impl Into<String>) -> Self {
        let field = field.into();
        self.push(move |run| async move { run.select(&field, None).await })
    }

    /// Choose the radio button of `field` with the value `value`.
    #[track_caller]
    pub fn radio(self, field: impl Into<String>, value: impl Into<String>) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move { run.radio(&field, &value).await })
    }

    /// Check the checkbox `field`, unless it is checked.
    #[track_caller]
    pub fn check(self, field: impl Into<String>) -> Self {
        let field = field.into();
        self.push(move |run| async move { run.check(&field, None, true).await })
    }

    /// Check the checkbox of `field` with the value `value`, as in a group named `tags[]`.
    #[track_caller]
    pub fn check_value(self, field: impl Into<String>, value: impl Into<String>) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move { run.check(&field, Some(&value), true).await })
    }

    /// Uncheck the checkbox `field`, if it is checked.
    #[track_caller]
    pub fn uncheck(self, field: impl Into<String>) -> Self {
        let field = field.into();
        self.push(move |run| async move { run.check(&field, None, false).await })
    }

    /// Uncheck the checkbox of `field` with the value `value`.
    #[track_caller]
    pub fn uncheck_value(self, field: impl Into<String>, value: impl Into<String>) -> Self {
        let (field, value) = (field.into(), value.into());
        self.push(move |run| async move { run.check(&field, Some(&value), false).await })
    }

    /// Choose the file at `path` in the file input `field`. A relative path starts at the
    /// application's directory.
    #[track_caller]
    pub fn attach(self, field: impl Into<String>, path: impl Into<String>) -> Self {
        let (field, path) = (field.into(), path.into());
        self.push(move |run| async move { run.attach(&field, &path).await })
    }

    /// Press the button `button`: a selector, a button's name or value, or its text.
    #[track_caller]
    pub fn press(self, button: impl Into<String>) -> Self {
        let button = button.into();
        self.push(move |run| async move { run.press(&button).await })
    }

    /// Press the button `button`, then wait until it is enabled again.
    #[track_caller]
    pub fn press_and_wait_for(self, button: impl Into<String>) -> Self {
        let button = button.into();
        self.push(move |run| async move { run.press_and_wait_for(&button).await })
    }

    /// Send keys to the element `selector` matches. Each group types its text, `{enter}` and
    /// the other names press their key, and modifiers at the start of a group, as in
    /// `{shift}taylor`, are held while the rest of the group types.
    #[track_caller]
    pub fn keys<I, S>(self, selector: impl Into<String>, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let selector = selector.into();
        let keys: Vec<String> = keys.into_iter().map(Into::into).collect();
        self.push(move |run| async move { run.keys(&selector, &keys).await })
    }

    /// Press, hold and type keys on whatever has the focus.
    #[track_caller]
    pub fn with_keyboard(self, keyboard: impl FnOnce(Keyboard) -> Keyboard) -> Self {
        let actions = keyboard(Keyboard::default()).actions;
        self.push(move |run| async move { run.keyboard(&actions).await })
    }

    // Dialogs

    /// Accept the JavaScript dialog that is open: OK on an alert, a confirm or a prompt.
    #[track_caller]
    pub fn accept_dialog(self) -> Self {
        self.push(|run| async move { run.answer_dialog(true).await })
    }

    /// Dismiss the JavaScript dialog that is open: Cancel on a confirm or a prompt.
    #[track_caller]
    pub fn dismiss_dialog(self) -> Self {
        self.push(|run| async move { run.answer_dialog(false).await })
    }

    /// Type `text` in the prompt that is open. Accepting the prompt answers with it.
    #[track_caller]
    pub fn type_in_dialog(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.push(move |run| async move { run.type_in_dialog(&text) })
    }

    /// Run `script` in the page as the body of a function, and carry on.
    #[track_caller]
    pub fn run_script(self, script: impl Into<String>) -> Self {
        let script = script.into();
        self.push(move |run| async move { run.script(&script).await.map(|_| ()) })
    }

    // Cookies

    /// Give the browser the cookie `name`, encrypted as the application encrypts its cookies.
    #[track_caller]
    pub fn add_cookie(self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let (name, value) = (name.into(), value.into());
        self.push(move |run| async move { run.add_cookie(&name, &value, true).await })
    }

    /// Give the browser the cookie `name`, as it is.
    #[track_caller]
    pub fn add_plain_cookie(self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let (name, value) = (name.into(), value.into());
        self.push(move |run| async move { run.add_cookie(&name, &value, false).await })
    }

    /// Delete the cookie `name`.
    #[track_caller]
    pub fn delete_cookie(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.push(move |run| async move { run.delete_cookie(&name).await })
    }

    // Users

    /// Log `user` in, through a route Dusk adds while the application runs its tests. The
    /// browser is left on that route's empty page, so visit a page next.
    #[track_caller]
    pub fn login_as<U: Authenticatable>(self, user: &U) -> Self {
        let user = user.clone();
        self.push(move |run| async move { auth::login(&run, user).await })
    }

    /// Log the user out, through a route Dusk adds while the application runs its tests.
    #[track_caller]
    pub fn logout(self) -> Self {
        self.push(|run| async move { auth::logout(&run).await })
    }

    /// Assert that the browser's user is logged in.
    #[track_caller]
    pub fn assert_authenticated(self) -> Self {
        self.push(|run| async move { auth::assert_authenticated(&run, true).await })
    }

    /// Assert that the browser's user is a guest.
    #[track_caller]
    pub fn assert_guest(self) -> Self {
        self.push(|run| async move { auth::assert_authenticated(&run, false).await })
    }

    /// Assert that the browser's user is logged in as `user`.
    #[track_caller]
    pub fn assert_authenticated_as<U: Authenticatable>(self, user: &U) -> Self {
        let user = user.clone();
        self.push(move |run| async move { auth::assert_authenticated_as(&run, user).await })
    }

    // Waiting

    /// Wait until the element `selector` matches is visible.
    #[track_caller]
    pub fn wait_for(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.wait_for(&selector).await })
    }

    /// Wait until the element `selector` matches is in the page, visible or not.
    #[track_caller]
    pub fn wait_until_present(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.wait_until_present(&selector).await })
    }

    /// Wait until the element `selector` matches is gone or hidden.
    #[track_caller]
    pub fn wait_until_missing(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.wait_until_missing(&selector).await })
    }

    /// Wait until `text` is visible.
    #[track_caller]
    pub fn wait_for_text(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.push(move |run| async move { run.wait_for_text(&text).await })
    }

    /// Wait until `text` is no longer visible.
    #[track_caller]
    pub fn wait_until_missing_text(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.push(move |run| async move { run.wait_until_missing_text(&text).await })
    }

    /// Wait until `text` is visible in the element `selector` matches.
    #[track_caller]
    pub fn wait_for_text_in(self, selector: impl Into<String>, text: impl Into<String>) -> Self {
        let (selector, text) = (selector.into(), text.into());
        self.push(move |run| async move { run.wait_for_text_in(&selector, &text).await })
    }

    /// Wait until a link whose text contains `text` is visible.
    #[track_caller]
    pub fn wait_for_link(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.push(move |run| async move { run.wait_for_link(&text).await })
    }

    /// Wait until the input, text area or select named `field` is visible.
    #[track_caller]
    pub fn wait_for_input(self, field: impl Into<String>) -> Self {
        let name = crate::run::quote(&field.into());
        self.wait_for(format!(
            "input[name='{name}'], textarea[name='{name}'], select[name='{name}']"
        ))
    }

    /// Wait until the browser is at `path`, or at the whole URL `path` when it starts with a
    /// scheme.
    #[track_caller]
    pub fn wait_for_location(self, path: impl Into<String>) -> Self {
        let path = path.into();
        self.push(move |run| async move { run.wait_for_location(&path).await })
    }

    /// Wait until the browser is at the route of `handler` with `params`.
    #[track_caller]
    pub fn wait_for_route<H, T>(self, handler: H, params: impl RouteParams) -> Self
    where
        H: RouteHandler<T>,
    {
        match route_path(handler, params) {
            Ok(path) => {
                let path = path.split(['?', '#']).next().unwrap_or_default().to_owned();
                self.wait_for_location(path)
            }
            Err(error) => self.fail(error),
        }
    }

    /// Wait until the element `selector` matches is enabled.
    #[track_caller]
    pub fn wait_until_enabled(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.wait_until_enabled(&selector, true).await })
    }

    /// Wait until the element `selector` matches is disabled.
    #[track_caller]
    pub fn wait_until_disabled(self, selector: impl Into<String>) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.wait_until_enabled(&selector, false).await })
    }

    /// Wait until the JavaScript expression `script` is true.
    #[track_caller]
    pub fn wait_until(self, script: impl Into<String>) -> Self {
        let script = script.into();
        self.push(move |run| async move { run.wait_until_script(&script).await })
    }

    /// Wait until a JavaScript dialog opens.
    #[track_caller]
    pub fn wait_for_dialog(self) -> Self {
        self.push(|run| async move { run.wait_for_dialog().await })
    }

    /// Run the steps `steps` adds, then wait until the page has loaded again.
    #[track_caller]
    pub fn wait_for_reload(self, steps: impl FnOnce(Self) -> Self) -> Self {
        let token = laravel::str::random(16);
        let marking = token.clone();
        let scope = self.scope.clone();
        let marked = self.push(move |run| async move { run.mark_page(&marking).await });
        marked
            .nest(scope, steps)
            .push(move |run| async move { run.wait_for_reload(&token).await })
    }

    /// Wait for an event of the type `kind` on the scope's element.
    #[track_caller]
    pub fn wait_for_event(self, kind: impl Into<String>) -> Self {
        let kind = kind.into();
        self.push(move |run| async move { run.wait_for_event(&kind, None).await })
    }

    /// Wait for an event of the type `kind` on `target`: `document`, `window`, or a selector.
    #[track_caller]
    pub fn wait_for_event_on(self, target: impl Into<String>, kind: impl Into<String>) -> Self {
        let (target, kind) = (target.into(), kind.into());
        self.push(move |run| async move { run.wait_for_event(&kind, Some(&target)).await })
    }
}

/// Keys to press, hold and type, for [`Steps::with_keyboard`].
///
/// ```no_run
/// # async fn test(browser: laravel_dusk::Browser) {
/// browser
///     .with_keyboard(|keyboard| keyboard.press("{shift}").type_("taylor").release("{shift}"))
///     .await;
/// # }
/// ```
#[derive(Debug, Default, Clone)]
#[must_use]
pub struct Keyboard {
    actions: Vec<KeyboardAction>,
}

impl Keyboard {
    /// Press a key and keep it down: `{shift}`, `{control}`, any of `keys`' names, or a
    /// character.
    pub fn press(mut self, key: impl Into<String>) -> Self {
        self.actions.push(KeyboardAction::Press(key.into()));
        self
    }

    /// Let go of a key.
    pub fn release(mut self, key: impl Into<String>) -> Self {
        self.actions.push(KeyboardAction::Release(key.into()));
        self
    }

    /// Type keys, in [`Steps::keys`]' syntax.
    pub fn type_(mut self, keys: impl Into<String>) -> Self {
        self.actions.push(KeyboardAction::Type(keys.into()));
        self
    }

    /// Wait `milliseconds`.
    pub fn pause(mut self, milliseconds: u64) -> Self {
        self.actions.push(KeyboardAction::Pause(milliseconds));
        self
    }
}

/// An assertion step that only needs its arguments.
macro_rules! assertion {
    ($(#[$meta:meta])* $name:ident($($arg:ident: $ty:ty),*) => |$run:ident| $body:expr) => {
        $(#[$meta])*
        #[track_caller]
        pub fn $name(self, $($arg: $ty),*) -> Self {
            $(let $arg = $arg.into();)*
            self.push(move |$run| async move {
                $(let $arg: String = $arg;)*
                $body.await
            })
        }
    };
}

impl Steps<'_> {
    assertion! {
        /// Assert that the page's title is `title`.
        assert_title(title: impl Into<String>) => |run| run.assert_title(&title)
    }
    assertion! {
        /// Assert that the page's title contains `title`.
        assert_title_contains(title: impl Into<String>) => |run| run.assert_title_contains(&title)
    }
    assertion! {
        /// Assert that `text` is visible in the scope.
        assert_see(text: impl Into<String>) => |run| run.assert_see_in("", &text, false)
    }
    assertion! {
        /// Assert that `text` isn't visible in the scope.
        assert_dont_see(text: impl Into<String>) => |run| run.assert_dont_see_in("", &text, false)
    }
    assertion! {
        /// Assert that `text` is visible in the scope, in any letter case.
        assert_see_ignoring_case(text: impl Into<String>) => |run| run.assert_see_in("", &text, true)
    }
    assertion! {
        /// Assert that `text` is visible in the element `selector` matches.
        assert_see_in(selector: impl Into<String>, text: impl Into<String>) => |run| run.assert_see_in(&selector, &text, false)
    }
    assertion! {
        /// Assert that `text` isn't visible in the element `selector` matches.
        assert_dont_see_in(selector: impl Into<String>, text: impl Into<String>) => |run| run.assert_dont_see_in(&selector, &text, false)
    }
    assertion! {
        /// Assert that the element `selector` matches shows some text.
        assert_see_anything_in(selector: impl Into<String>) => |run| run.assert_see_anything_in(&selector)
    }
    assertion! {
        /// Assert that the element `selector` matches shows no text.
        assert_see_nothing_in(selector: impl Into<String>) => |run| run.assert_see_nothing_in(&selector)
    }
    assertion! {
        /// Assert that the page's HTML contains `code`.
        assert_source_has(code: impl Into<String>) => |run| run.assert_source(&code, true)
    }
    assertion! {
        /// Assert that the page's HTML doesn't contain `code`.
        assert_source_missing(code: impl Into<String>) => |run| run.assert_source(&code, false)
    }
    assertion! {
        /// Assert that a visible link's text contains `text`.
        assert_see_link(text: impl Into<String>) => |run| run.assert_see_link(&text, true)
    }
    assertion! {
        /// Assert that no visible link's text contains `text`.
        assert_dont_see_link(text: impl Into<String>) => |run| run.assert_see_link(&text, false)
    }
    assertion! {
        /// Assert that `field` holds `value`.
        assert_input_value(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_input_value(&field, &value, true)
    }
    assertion! {
        /// Assert that `field` doesn't hold `value`.
        assert_input_value_is_not(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_input_value(&field, &value, false)
    }
    assertion! {
        /// Assert that an input, text area or select named `field` is in the page.
        assert_input_present(field: impl Into<String>) => |run| run.assert_input_present(&field)
    }
    assertion! {
        /// Assert that no input, text area or select named `field` is visible.
        assert_input_missing(field: impl Into<String>) => |run| run.assert_input_missing(&field)
    }
    assertion! {
        /// Assert that the checkbox `field` is checked.
        assert_checked(field: impl Into<String>) => |run| run.assert_checked(&field, None, true)
    }
    assertion! {
        /// Assert that the checkbox `field` isn't checked.
        assert_not_checked(field: impl Into<String>) => |run| run.assert_checked(&field, None, false)
    }
    assertion! {
        /// Assert that the checkbox `field` is neither checked nor unchecked.
        assert_indeterminate(field: impl Into<String>) => |run| run.assert_indeterminate(&field, None)
    }
    assertion! {
        /// Assert that the radio button of `field` with the value `value` is chosen.
        assert_radio_selected(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_radio_selected(&field, &value, true)
    }
    assertion! {
        /// Assert that the radio button of `field` with the value `value` isn't chosen.
        assert_radio_not_selected(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_radio_selected(&field, &value, false)
    }
    assertion! {
        /// Assert that the option with the value `value` is chosen in the select `field`.
        assert_selected(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_selected(&field, &value, true)
    }
    assertion! {
        /// Assert that the option with the value `value` isn't chosen in the select `field`.
        assert_not_selected(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_selected(&field, &value, false)
    }
    assertion! {
        /// Assert that the select `field` has an option with the value `value`.
        assert_select_has_option(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_select_options(&field, &[value], true)
    }
    assertion! {
        /// Assert that the select `field` has no option with the value `value`.
        assert_select_missing_option(field: impl Into<String>, value: impl Into<String>) => |run| run.assert_select_options(&field, &[value], false)
    }
    assertion! {
        /// Assert that the element `selector` matches has the value `value`.
        assert_value(selector: impl Into<String>, value: impl Into<String>) => |run| run.assert_value(&selector, &value, true)
    }
    assertion! {
        /// Assert that the element `selector` matches doesn't have the value `value`.
        assert_value_is_not(selector: impl Into<String>, value: impl Into<String>) => |run| run.assert_value(&selector, &value, false)
    }
    assertion! {
        /// Assert that the element `selector` matches has the attribute `attribute` set to `value`.
        assert_attribute(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>) => |run| run.assert_attribute(&selector, &attribute, &value)
    }
    assertion! {
        /// Assert that the element `selector` matches doesn't have the attribute `attribute`.
        assert_attribute_missing(selector: impl Into<String>, attribute: impl Into<String>) => |run| run.assert_attribute_missing(&selector, &attribute)
    }
    assertion! {
        /// Assert that the element `selector` matches has the attribute `attribute`, containing `value`.
        assert_attribute_contains(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>) => |run| run.assert_attribute_contains(&selector, &attribute, &value, true)
    }
    assertion! {
        /// Assert that the attribute `attribute` of the element `selector` matches doesn't contain `value`.
        assert_attribute_doesnt_contain(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>) => |run| run.assert_attribute_contains(&selector, &attribute, &value, false)
    }
    assertion! {
        /// Assert that the element `selector` matches has the attribute `aria-{attribute}` set to `value`.
        assert_aria_attribute(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>) => |run| run.assert_attribute(&selector, &format!("aria-{attribute}"), &value)
    }
    assertion! {
        /// Assert that the element `selector` matches has the attribute `data-{attribute}` set to `value`.
        assert_data_attribute(selector: impl Into<String>, attribute: impl Into<String>, value: impl Into<String>) => |run| run.assert_attribute(&selector, &format!("data-{attribute}"), &value)
    }
    assertion! {
        /// Assert that the element `selector` matches is visible.
        assert_visible(selector: impl Into<String>) => |run| run.assert_visible(&selector)
    }
    assertion! {
        /// Assert that the element `selector` matches is in the page, visible or not.
        assert_present(selector: impl Into<String>) => |run| run.assert_present(&selector, true)
    }
    assertion! {
        /// Assert that nothing in the page matches `selector`.
        assert_not_present(selector: impl Into<String>) => |run| run.assert_present(&selector, false)
    }
    assertion! {
        /// Assert that the element `selector` matches isn't visible, or isn't there.
        assert_missing(selector: impl Into<String>) => |run| run.assert_missing(&selector)
    }
    assertion! {
        /// Assert that the field `field` is enabled.
        assert_enabled(field: impl Into<String>) => |run| run.assert_enabled(&field, true)
    }
    assertion! {
        /// Assert that the field `field` is disabled.
        assert_disabled(field: impl Into<String>) => |run| run.assert_enabled(&field, false)
    }
    assertion! {
        /// Assert that the button `button` is enabled.
        assert_button_enabled(button: impl Into<String>) => |run| run.assert_button_enabled(&button, true)
    }
    assertion! {
        /// Assert that the button `button` is disabled.
        assert_button_disabled(button: impl Into<String>) => |run| run.assert_button_enabled(&button, false)
    }
    assertion! {
        /// Assert that the field `field` has the focus.
        assert_focused(field: impl Into<String>) => |run| run.assert_focused(&field, true)
    }
    assertion! {
        /// Assert that the field `field` doesn't have the focus.
        assert_not_focused(field: impl Into<String>) => |run| run.assert_focused(&field, false)
    }
    assertion! {
        /// Assert that the URL, without its query string, is `url`. `*` stands for any text.
        assert_url_is(url: impl Into<String>) => |run| run.assert_url_is(&url)
    }
    assertion! {
        /// Assert that the URL's scheme is `scheme`.
        assert_scheme_is(scheme: impl Into<String>) => |run| run.assert_url_part("scheme", &scheme, true)
    }
    assertion! {
        /// Assert that the URL's scheme isn't `scheme`.
        assert_scheme_is_not(scheme: impl Into<String>) => |run| run.assert_url_part("scheme", &scheme, false)
    }
    assertion! {
        /// Assert that the URL's host is `host`.
        assert_host_is(host: impl Into<String>) => |run| run.assert_url_part("host", &host, true)
    }
    assertion! {
        /// Assert that the URL's host isn't `host`.
        assert_host_is_not(host: impl Into<String>) => |run| run.assert_url_part("host", &host, false)
    }
    assertion! {
        /// Assert that the URL's path is `path`. `*` stands for any text.
        assert_path_is(path: impl Into<String>) => |run| run.assert_path("is", &path)
    }
    assertion! {
        /// Assert that the URL's path isn't `path`.
        assert_path_is_not(path: impl Into<String>) => |run| run.assert_path("is_not", &path)
    }
    assertion! {
        /// Assert that the URL's path starts with `path`.
        assert_path_begins_with(path: impl Into<String>) => |run| run.assert_path("begins", &path)
    }
    assertion! {
        /// Assert that the URL's path ends with `path`.
        assert_path_ends_with(path: impl Into<String>) => |run| run.assert_path("ends", &path)
    }
    assertion! {
        /// Assert that the URL's path contains `path`.
        assert_path_contains(path: impl Into<String>) => |run| run.assert_path("contains", &path)
    }
    assertion! {
        /// Assert that the query string has the parameter `name`.
        assert_query_string_has(name: impl Into<String>) => |run| run.assert_query_string(&name, None, true)
    }
    assertion! {
        /// Assert that the query string's parameter `name` is `value`. Several values of a
        /// `name[]` parameter are compared joined by commas.
        assert_query_string_has_value(name: impl Into<String>, value: impl Into<String>) => |run| run.assert_query_string(&name, Some(&value), true)
    }
    assertion! {
        /// Assert that the query string doesn't have the parameter `name`.
        assert_query_string_missing(name: impl Into<String>) => |run| run.assert_query_string(&name, None, false)
    }
    assertion! {
        /// Assert that the URL's fragment is `fragment`. `*` stands for any text.
        assert_fragment_is(fragment: impl Into<String>) => |run| run.assert_fragment("is", &fragment)
    }
    assertion! {
        /// Assert that the URL's fragment starts with `fragment`.
        assert_fragment_begins_with(fragment: impl Into<String>) => |run| run.assert_fragment("begins", &fragment)
    }
    assertion! {
        /// Assert that the URL's fragment isn't `fragment`.
        assert_fragment_is_not(fragment: impl Into<String>) => |run| run.assert_fragment("is_not", &fragment)
    }
    assertion! {
        /// Assert that the browser has the encrypted cookie `name`.
        assert_has_cookie(name: impl Into<String>) => |run| run.assert_cookie(&name, true, None, true)
    }
    assertion! {
        /// Assert that the browser has the cookie `name`.
        assert_has_plain_cookie(name: impl Into<String>) => |run| run.assert_cookie(&name, false, None, true)
    }
    assertion! {
        /// Assert that the browser doesn't have the encrypted cookie `name`.
        assert_cookie_missing(name: impl Into<String>) => |run| run.assert_cookie(&name, true, None, false)
    }
    assertion! {
        /// Assert that the browser doesn't have the cookie `name`.
        assert_plain_cookie_missing(name: impl Into<String>) => |run| run.assert_cookie(&name, false, None, false)
    }
    assertion! {
        /// Assert that the encrypted cookie `name` holds `value`.
        assert_cookie_value(name: impl Into<String>, value: impl Into<String>) => |run| run.assert_cookie(&name, true, Some(&value), true)
    }
    assertion! {
        /// Assert that the cookie `name` holds `value`.
        assert_plain_cookie_value(name: impl Into<String>, value: impl Into<String>) => |run| run.assert_cookie(&name, false, Some(&value), true)
    }

    /// Assert that a JavaScript dialog with the message `message` is open.
    #[track_caller]
    pub fn assert_dialog_opened(self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.push(move |run| async move { run.assert_dialog_opened(&message) })
    }

    /// Assert that the element `selector` matches is in the page `count` times.
    #[track_caller]
    pub fn assert_count(self, selector: impl Into<String>, count: usize) -> Self {
        let selector = selector.into();
        self.push(move |run| async move { run.assert_count(&selector, count).await })
    }

    /// Assert that the JavaScript expression `expression` gives `expected`.
    #[track_caller]
    pub fn assert_script(self, expression: impl Into<String>, expected: impl Into<Value>) -> Self {
        let (expression, expected) = (expression.into(), expected.into());
        self.push(move |run| async move { run.assert_script(&expression, &expected).await })
    }

    /// Assert that the select `field` has options with all of these values.
    #[track_caller]
    pub fn assert_select_has_options<I, S>(self, field: impl Into<String>, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let field = field.into();
        let values: Vec<String> = values.into_iter().map(Into::into).collect();
        self.push(move |run| async move { run.assert_select_options(&field, &values, true).await })
    }

    /// Assert that the select `field` has no option with any of these values.
    #[track_caller]
    pub fn assert_select_missing_options<I, S>(self, field: impl Into<String>, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let field = field.into();
        let values: Vec<String> = values.into_iter().map(Into::into).collect();
        self.push(move |run| async move { run.assert_select_options(&field, &values, false).await })
    }

    /// Assert that the URL's port is `port`.
    #[track_caller]
    pub fn assert_port_is(self, port: impl ToString) -> Self {
        let port = port.to_string();
        self.push(move |run| async move { run.assert_url_part("port", &port, true).await })
    }

    /// Assert that the URL's port isn't `port`.
    #[track_caller]
    pub fn assert_port_is_not(self, port: impl ToString) -> Self {
        let port = port.to_string();
        self.push(move |run| async move { run.assert_url_part("port", &port, false).await })
    }

    /// Assert that the browser is at the route of `handler` with `params`.
    #[track_caller]
    pub fn assert_route_is<H, T>(self, handler: H, params: impl RouteParams) -> Self
    where
        H: RouteHandler<T>,
    {
        match route_path(handler, params) {
            Ok(path) => {
                let path = path.split(['?', '#']).next().unwrap_or_default().to_owned();
                self.assert_path_is(path)
            }
            Err(error) => self.fail(error),
        }
    }

    /// Assert that the page's console has no errors: no `console.error`, no uncaught exception,
    /// and no resource that failed to load, other than the ignored messages.
    #[track_caller]
    pub fn assert_no_console_errors(self) -> Self {
        self.push(|run| async move { run.assert_no_console_errors() })
    }

    /// Assert that a console message contains `text`.
    #[track_caller]
    pub fn assert_console_logged(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.push(move |run| async move { run.assert_console_logged(&text) })
    }
}
