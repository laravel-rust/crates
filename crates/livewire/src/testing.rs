//! Testing components the way the browser uses them: `Livewire::test`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::IntoFuture;
use std::marker::PhantomData;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use laravel::Application;
use laravel::auth::Authenticatable;
use laravel::http::{IntoResponse, Json, Request, Response, StatusCode};
use laravel::routing::Params;
use laravel::testing::{MakesHttpRequests, TestRequest, TestResponse};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::BoxFuture;
use crate::component::Component;
use crate::config::LivewireConfig;
use crate::errors::ErrorBag;
use crate::frame::Scope;
use crate::lifecycle::{self, redirect_of};
use crate::registry::Registry;
use crate::snapshot::Snapshot;
use crate::value::extract;

/// The route that mounts a component for [`Livewire::test`]. It exists only while the
/// application runs with `APP_ENV=testing`.
pub(crate) const MOUNT_URI: &str = "/_livewire/test/{token}";

/// A component waiting to be mounted for a test: its name and parameters.
type Pending = (String, Map<String, Value>);

/// Components waiting to be mounted for a test, by one-time token.
static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(Mutex::default);

/// The errors each component had when its state was last sent, by component ID, while the
/// application runs with `APP_ENV=testing`. The snapshot keeps only the errors of properties, as
/// PHP's does, but a test asks about every error the component had, as PHP's `assertHasErrors`
/// does: one from `add_error("bob", ..)` or from `invalid!` with a field of its own too.
static DEHYDRATED_ERRORS: LazyLock<Mutex<HashMap<String, ErrorBag>>> =
    LazyLock::new(Mutex::default);

/// The most components whose errors are kept at a time, so that an application that runs with
/// `APP_ENV=testing` for long doesn't grow without end.
const MAX_RECORDED: usize = 4096;

/// Keeps the errors that the component `id` had when its state was sent, for [`Testable::errors`],
/// while the application runs with `APP_ENV=testing`.
pub(crate) fn record_errors(id: &str, errors: &ErrorBag) {
    if laravel::config().app.env.as_str() != "testing" {
        return;
    }
    let mut recorded = DEHYDRATED_ERRORS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if recorded.len() >= MAX_RECORDED && !recorded.contains_key(id) {
        recorded.clear();
    }
    recorded.insert(id.to_owned(), errors.clone());
}

/// `GET /_livewire/test/{token}`: mounts the component a test asked for, and answers with its
/// HTML, snapshot and effects as JSON.
///
/// # Errors
///
/// Fails with `404` for an unknown token, and as mounting the component fails.
pub async fn mount(Params(token): Params<String>, request: Request) -> laravel::Result<Response> {
    let pending = PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&token);
    let (name, props) = pending.ok_or_else(|| laravel::abort(404))?;
    let registration = Registry::get()
        .find(&name)
        .ok_or_else(|| laravel::abort(404))?;

    let (scope, own_scope) = match Scope::current() {
        Some(scope) => (scope, false),
        None => (Scope::new(false), true),
    };
    scope.set_request(Arc::new(request));
    let origin = lifecycle::Origin::of(&scope);
    let mounting = lifecycle::mount(
        registration,
        props,
        lifecycle::Mounting {
            parent: None,
            origin,
            route_params: Vec::new(),
        },
        &scope,
    );
    let result = if own_scope {
        Arc::clone(&scope).run(mounting).await
    } else {
        mounting.await
    };
    match result {
        Ok(mounted) => Ok(Json(json!({
            "id": mounted.id,
            "html": mounted.html,
            "snapshot": mounted.snapshot,
            "effects": mounted.effects,
        }))
        .into_response()),
        Err(error) => match redirect_of(&error) {
            Some(url) => Ok(Json(json!({ "redirect": url })).into_response()),
            None => Err(error),
        },
    }
}

type Prepare = Arc<dyn Fn(TestRequest) -> TestRequest + Send + Sync>;

/// `text` for a query string: everything but letters, digits, `-`, `_`, `.`, `[` and `]` as
/// `%XX`.
fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.[]".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Tests a component through the same requests livewire.js sends.
///
/// ```no_run
/// # use laravel_livewire::prelude::*;
/// # #[derive(Default, Component)] pub struct Counter { pub count: i64 }
/// # #[component] impl Counter { #[action] fn increment(&mut self) { self.count += 1; } }
/// use laravel::testing::prelude::*;
/// use laravel_livewire::Livewire;
///
/// #[laravel::test]
/// async fn the_counter_counts(app: Application) {
///     let mut counter = Livewire::test::<Counter>(&app).await;
///
///     counter.call("increment", ()).await.assert_set("count", 1).assert_see("1");
/// }
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Livewire;

impl Livewire {
    /// Mounts the component `C` in `app`, once awaited.
    pub fn test<C: Component>(app: &Application) -> PendingTest<C> {
        PendingTest {
            app: app.clone(),
            params: Map::new(),
            query: Vec::new(),
            prepare: Vec::new(),
            component: PhantomData,
        }
    }
}

/// A component test that hasn't mounted the component yet. Await it to mount the component.
#[must_use = "a test mounts its component when it is awaited"]
pub struct PendingTest<C> {
    app: Application,
    params: Map<String, Value>,
    query: Vec<(String, String)>,
    prepare: Vec<Prepare>,
    component: PhantomData<fn() -> C>,
}

impl<C> std::fmt::Debug for PendingTest<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingTest")
            .field("params", &self.params)
            .finish_non_exhaustive()
    }
}

impl<C: Component> PendingTest<C> {
    /// Passes a parameter to `mount`, and sets the public property of the same name.
    pub fn with(mut self, name: &str, value: impl Serialize) -> Self {
        self.params.insert(
            name.to_owned(),
            serde_json::to_value(value).unwrap_or(Value::Null),
        );
        self
    }

    /// Puts `name=value` in the query string of the page the component mounts on, which is
    /// where its `#[url]` properties take their first values from, as Livewire's
    /// `withQueryParams` does. A name may use brackets, as in `filters[status]`.
    ///
    /// The test's later requests carry no `Referer`, so a component that first renders during
    /// one of them, such as a child that its parent starts to show, finds no query string
    /// unless [`with_request`](Self::with_request) adds that header.
    pub fn with_query(mut self, name: &str, value: impl ToString) -> Self {
        self.query.push((name.to_owned(), value.to_string()));
        self
    }

    /// Makes every request of the test as `user`.
    pub fn acting_as<U: Authenticatable>(mut self, user: &U) -> Self {
        let user = user.clone();
        self.prepare.push(Arc::new(move |request: TestRequest| {
            request.acting_as(&user)
        }));
        self
    }

    /// Changes every request of the test, such as to add a header.
    pub fn with_request(
        mut self,
        prepare: impl Fn(TestRequest) -> TestRequest + Send + Sync + 'static,
    ) -> Self {
        self.prepare.push(Arc::new(prepare));
        self
    }
}

impl<C: Component> IntoFuture for PendingTest<C> {
    type Output = Testable<C>;
    type IntoFuture = BoxFuture<'static, Testable<C>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let token = laravel::str::random(40);
            PENDING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(token.clone(), (C::name().to_owned(), self.params));
            let mut testable = Testable {
                app: self.app,
                prepare: self.prepare,
                response: None,
                status: StatusCode::OK,
                failure: None,
                id: String::new(),
                snapshot: None,
                data: Value::Null,
                html: String::new(),
                effects: Map::new(),
                component: PhantomData,
            };
            let mut uri = MOUNT_URI.replace("{token}", &token);
            for (index, (name, value)) in self.query.iter().enumerate() {
                uri.push(if index == 0 { '?' } else { '&' });
                uri.push_str(&percent_encode(name));
                uri.push('=');
                uri.push_str(&percent_encode(value));
            }
            let request = testable.prepared(testable.app.get(uri));
            let response = request.await;
            testable.status = response.status();
            if response.status().is_success() {
                let body = response.json();
                if let Some(url) = body.get("redirect").and_then(Value::as_str) {
                    testable
                        .effects
                        .insert("redirect".to_owned(), Value::String(url.to_owned()));
                } else {
                    testable.id = body["id"].as_str().unwrap_or_default().to_owned();
                    testable.html = body["html"].as_str().unwrap_or_default().to_owned();
                    testable.effects = body["effects"].as_object().cloned().unwrap_or_default();
                    testable.set_snapshot(body["snapshot"].as_str().unwrap_or_default());
                }
            } else {
                testable.failure = Some(response.text());
            }
            testable.response = Some(response);
            testable
        })
    }
}

/// A mounted component in a test. Its methods send the requests livewire.js sends: [`set`]
/// changes a property, [`call`] calls an action, [`dispatch`] sends an event to the component's
/// listeners. The assertions check the state, the HTML and the effects of the last response.
///
/// [`set`]: Self::set
/// [`call`]: Self::call
/// [`dispatch`]: Self::dispatch
pub struct Testable<C> {
    app: Application,
    prepare: Vec<Prepare>,
    response: Option<TestResponse>,
    status: StatusCode,
    failure: Option<String>,
    id: String,
    snapshot: Option<String>,
    data: Value,
    html: String,
    effects: Map<String, Value>,
    component: PhantomData<fn() -> C>,
}

impl<C> std::fmt::Debug for Testable<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Testable")
            .field("id", &self.id)
            .field("status", &self.status)
            .field("data", &self.data)
            .finish_non_exhaustive()
    }
}

impl<C: Component> Testable<C> {
    fn prepared(&self, mut request: TestRequest) -> TestRequest {
        if let Some(response) = &self.response {
            request = request.with_cookies_from(response);
        }
        for prepare in &self.prepare {
            request = prepare(request);
        }
        request
    }

    fn set_snapshot(&mut self, encoded: &str) {
        if let Ok(snapshot) = Snapshot::parse(encoded) {
            self.data = extract(&Value::Object(snapshot.data.clone()));
        }
        self.snapshot = Some(encoded.to_owned());
    }

    #[track_caller]
    fn require_snapshot(&self) -> &str {
        match &self.snapshot {
            Some(snapshot) => snapshot,
            None => panic!(
                "the `{}` component didn't mount: the response was {}{}",
                C::name(),
                self.status,
                self.failure
                    .as_deref()
                    .map(|text| format!("\n\n{}", excerpt(text)))
                    .unwrap_or_default()
            ),
        }
    }

    /// Sends an update with property changes and calls, as livewire.js does. The other methods
    /// call this.
    #[track_caller]
    pub fn update(
        &mut self,
        updates: Map<String, Value>,
        calls: Vec<(String, Vec<Value>)>,
    ) -> BoxFuture<'_, &mut Self> {
        let snapshot = self.require_snapshot().to_owned();
        Box::pin(async move {
            let calls: Vec<Value> = calls
                .into_iter()
                .map(|(method, params)| json!({ "path": "", "method": method, "params": params }))
                .collect();
            let payload = json!({
                "_token": "",
                "components": [{ "snapshot": snapshot, "updates": updates, "calls": calls }],
            });
            let uri = LivewireConfig::current_in(&self.app).update_uri;
            let request = self
                .prepared(self.app.post(uri))
                .header("x-livewire", "")
                .json(payload);
            let response = request.await;
            self.status = response.status();
            self.effects = Map::new();
            if response.status().is_success() {
                self.failure = None;
                let body = response.json();
                let component = &body["components"][0];
                self.effects = component["effects"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                if let Some(html) = self.effects.get("html").and_then(Value::as_str) {
                    self.html = html.to_owned();
                }
                self.set_snapshot(component["snapshot"].as_str().unwrap_or_default());
            } else {
                self.failure = Some(response.text());
            }
            self.response = Some(response);
            self
        })
    }

    /// Sets a public property, as `wire:model` does. `path` may reach inside it, as in
    /// `form.email` or `items.0.name`.
    #[track_caller]
    pub fn set(&mut self, path: &str, value: impl Serialize) -> BoxFuture<'_, &mut Self> {
        let mut updates = Map::new();
        updates.insert(
            path.to_owned(),
            serde_json::to_value(value).unwrap_or(Value::Null),
        );
        self.update(updates, Vec::new())
    }

    /// Flips a boolean property, as `$toggle` does.
    #[track_caller]
    pub fn toggle(&mut self, path: &str) -> BoxFuture<'_, &mut Self> {
        let current = self.get::<bool>(path).unwrap_or(false);
        self.set(path, !current)
    }

    /// Calls an action with its arguments: `()` for none, a value for one, or a tuple or list.
    #[track_caller]
    pub fn call(&mut self, method: &str, params: impl Serialize) -> BoxFuture<'_, &mut Self> {
        let params = match serde_json::to_value(params).unwrap_or(Value::Null) {
            Value::Null => Vec::new(),
            Value::Array(params) => params,
            other => vec![other],
        };
        self.update(Map::new(), vec![(method.to_owned(), params)])
    }

    /// Sends an event to the component's listeners, as a dispatch from the page does. `params`
    /// is a map of parameters by name, a list, or `()`.
    #[track_caller]
    pub fn dispatch(&mut self, event: &str, params: impl Serialize) -> BoxFuture<'_, &mut Self> {
        let params = match serde_json::to_value(params).unwrap_or(Value::Null) {
            Value::Null => Value::Object(Map::new()),
            other => other,
        };
        self.update(
            Map::new(),
            vec![(
                "__dispatch".to_owned(),
                vec![Value::String(event.to_owned()), params],
            )],
        )
    }

    /// Sends an update without changes, as `$refresh` does.
    #[track_caller]
    pub fn refresh(&mut self) -> BoxFuture<'_, &mut Self> {
        self.update(Map::new(), Vec::new())
    }

    /// A public property's value, as the snapshot holds it.
    #[must_use]
    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Option<T> {
        crate::value::from_value(lookup(&self.data, path)?.clone()).ok()
    }

    /// The component's snapshot as the browser holds it, or `None` when it didn't mount.
    #[must_use]
    pub fn snapshot(&self) -> Option<&str> {
        self.snapshot.as_deref()
    }

    /// The component's last HTML.
    #[must_use]
    pub fn html(&self) -> &str {
        &self.html
    }

    /// The component's ID.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The effects of the last response, such as `dispatches` and `redirect`.
    #[must_use]
    pub const fn effects(&self) -> &Map<String, Value> {
        &self.effects
    }

    /// The last response.
    #[must_use]
    pub const fn response(&self) -> Option<&TestResponse> {
        self.response.as_ref()
    }

    /// The validation errors the component had when it last rendered, also those of fields that
    /// aren't properties, such as `add_error("bob", ..)` adds. Those don't travel to the next
    /// request: the state that the browser sends back keeps the errors of properties only.
    #[must_use]
    pub fn errors(&self) -> ErrorBag {
        let recorded = DEHYDRATED_ERRORS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&self.id)
            .cloned();
        // Only while the last response succeeded: a failed one sent no state...
        if let Some(errors) = recorded.filter(|_| self.failure.is_none()) {
            return errors;
        }
        self.snapshot
            .as_deref()
            .and_then(|snapshot| Snapshot::parse(snapshot).ok())
            .map(|snapshot| ErrorBag::from_map(snapshot.errors()))
            .unwrap_or_default()
    }

    fn context(&self) -> String {
        let mut context = format!("\n\nthe last response was {}", self.status);
        if let Some(failure) = &self.failure {
            let _ = write!(context, ":\n{}", excerpt(failure));
        }
        context
    }

    /// Asserts that a public property holds `expected`.
    #[track_caller]
    pub fn assert_set(&self, path: &str, expected: impl Serialize) -> &Self {
        let expected = serde_json::to_value(expected).unwrap_or(Value::Null);
        let actual = lookup(&self.data, path);
        assert!(
            actual == Some(&expected),
            "expected `{path}` to be {expected}, but it is {}{}",
            actual.map_or_else(|| "missing".to_owned(), ToString::to_string),
            self.context()
        );
        self
    }

    /// Asserts that a public property doesn't hold `value`.
    #[track_caller]
    pub fn assert_not_set(&self, path: &str, value: impl Serialize) -> &Self {
        let value = serde_json::to_value(value).unwrap_or(Value::Null);
        assert!(
            lookup(&self.data, path) != Some(&value),
            "expected `{path}` not to be {value}{}",
            self.context()
        );
        self
    }

    /// Asserts that a list or map property has `count` items.
    #[track_caller]
    pub fn assert_count(&self, path: &str, count: usize) -> &Self {
        let actual = lookup(&self.data, path).and_then(|value| match value {
            Value::Array(items) => Some(items.len()),
            Value::Object(entries) => Some(entries.len()),
            _ => None,
        });
        assert_eq!(
            actual,
            Some(count),
            "expected `{path}` to have {count} items{}",
            self.context()
        );
        self
    }

    /// Asserts that the HTML contains `text`, HTML-escaped or as written. The snapshot and
    /// effects on the root element don't count.
    #[track_caller]
    pub fn assert_see(&self, text: &str) -> &Self {
        let html = strip_initial_data(&self.html);
        assert!(
            contains(&html, text),
            "expected the HTML to contain `{text}`\n\n{}{}",
            excerpt(&html),
            self.context()
        );
        self
    }

    /// Asserts that the HTML doesn't contain `text`.
    #[track_caller]
    pub fn assert_dont_see(&self, text: &str) -> &Self {
        let html = strip_initial_data(&self.html);
        assert!(
            !contains(&html, text),
            "expected the HTML not to contain `{text}`\n\n{}",
            excerpt(&html)
        );
        self
    }

    /// Asserts that the HTML contains `markup` as written.
    #[track_caller]
    pub fn assert_see_html(&self, markup: &str) -> &Self {
        let html = strip_initial_data(&self.html);
        assert!(
            html.contains(markup),
            "expected the HTML to contain `{markup}`\n\n{}{}",
            excerpt(&html),
            self.context()
        );
        self
    }

    /// Asserts that the HTML doesn't contain `markup` as written.
    #[track_caller]
    pub fn assert_dont_see_html(&self, markup: &str) -> &Self {
        let html = strip_initial_data(&self.html);
        assert!(
            !html.contains(markup),
            "expected the HTML not to contain `{markup}`\n\n{}",
            excerpt(&html)
        );
        self
    }

    /// Asserts that each field has a validation error, or that there is one when `fields` is
    /// empty.
    #[track_caller]
    pub fn assert_has_errors(&self, fields: &[&str]) -> &Self {
        let errors = self.errors();
        if fields.is_empty() {
            assert!(
                !errors.is_empty(),
                "expected validation errors, but there are none{}",
                self.context()
            );
        }
        for field in fields {
            assert!(
                errors.has(field),
                "expected a validation error for `{field}`, but the errors are {:?}{}",
                errors.fields().collect::<Vec<_>>(),
                self.context()
            );
        }
        self
    }

    /// Asserts that a field's validation errors include `message`.
    #[track_caller]
    pub fn assert_has_error_message(&self, field: &str, message: &str) -> &Self {
        let errors = self.errors();
        assert!(
            errors.get(field).iter().any(|actual| actual == message),
            "expected the error `{message}` for `{field}`, but its errors are {:?}",
            errors.get(field)
        );
        self
    }

    /// Asserts that none of `fields` has a validation error, or that there are none at all when
    /// `fields` is empty.
    #[track_caller]
    pub fn assert_has_no_errors(&self, fields: &[&str]) -> &Self {
        let errors = self.errors();
        if fields.is_empty() {
            assert!(
                errors.is_empty(),
                "expected no validation errors, but there are {:?}{}",
                errors.iter().collect::<Vec<_>>(),
                self.context()
            );
        }
        for field in fields {
            assert!(
                !errors.has(field),
                "expected no validation error for `{field}`, but there is {:?}",
                errors.get(field)
            );
        }
        self
    }

    fn dispatched(&self) -> Vec<&Value> {
        self.effects
            .get("dispatches")
            .and_then(Value::as_array)
            .map(|dispatches| dispatches.iter().collect())
            .unwrap_or_default()
    }

    /// Asserts that the last request dispatched `event`.
    #[track_caller]
    pub fn assert_dispatched(&self, event: &str) -> &Self {
        let dispatched = self.dispatched();
        assert!(
            dispatched.iter().any(|dispatch| dispatch["name"] == event),
            "expected `{event}` to be dispatched, but these were: {:?}{}",
            dispatched
                .iter()
                .map(|dispatch| dispatch["name"].to_string())
                .collect::<Vec<_>>(),
            self.context()
        );
        self
    }

    /// Asserts that the last request dispatched `event` with these parameters, given as a map or
    /// a list: each one given, by name or by position, has the value given, and the event may
    /// have others, as Livewire's `assertDispatched` checks.
    #[track_caller]
    pub fn assert_dispatched_with(&self, event: &str, params: impl Serialize) -> &Self {
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        let dispatched = self.dispatched();
        assert!(
            dispatched
                .iter()
                .any(|dispatch| dispatch["name"] == event
                    && has_params(&dispatch["params"], &params)),
            "expected `{event}` to be dispatched with {params}, but these were: {dispatched:?}{}",
            self.context()
        );
        self
    }

    /// Asserts that the last request dispatched `event` to the components of type `T`.
    #[track_caller]
    pub fn assert_dispatched_to<T: Component>(&self, event: &str) -> &Self {
        let dispatched = self.dispatched();
        assert!(
            dispatched
                .iter()
                .any(|dispatch| dispatch["name"] == event && dispatch["to"] == T::name()),
            "expected `{event}` to be dispatched to `{}`, but these were: {dispatched:?}{}",
            T::name(),
            self.context()
        );
        self
    }

    /// Asserts that the last request didn't dispatch `event`.
    #[track_caller]
    pub fn assert_not_dispatched(&self, event: &str) -> &Self {
        assert!(
            !self
                .dispatched()
                .iter()
                .any(|dispatch| dispatch["name"] == event),
            "expected `{event}` not to be dispatched"
        );
        self
    }

    /// Asserts that the component redirected, to `url` when it isn't empty. A path matches a
    /// whole URL with the same path.
    #[track_caller]
    pub fn assert_redirect(&self, url: &str) -> &Self {
        let redirect = self.effects.get("redirect").and_then(Value::as_str);
        assert!(
            redirect.is_some(),
            "expected a redirect, but there was none{}",
            self.context()
        );
        let redirect = redirect.unwrap_or_default();
        assert!(
            url.is_empty() || redirect == url || redirect.ends_with(url) && url.starts_with('/'),
            "expected a redirect to `{url}`, but it went to `{redirect}`"
        );
        self
    }

    /// Asserts that the component redirected with `wire:navigate`.
    #[track_caller]
    pub fn assert_redirect_navigate(&self, url: &str) -> &Self {
        self.assert_redirect(url);
        assert_eq!(
            self.effects.get("redirectUsingNavigate"),
            Some(&Value::Bool(true)),
            "expected the redirect to use wire:navigate"
        );
        self
    }

    /// Asserts that the component didn't redirect.
    #[track_caller]
    pub fn assert_no_redirect(&self) -> &Self {
        assert!(
            !self.effects.contains_key("redirect"),
            "expected no redirect, but the component redirected to {}",
            self.effects["redirect"]
        );
        self
    }

    /// Asserts that the last call returned `expected`.
    #[track_caller]
    pub fn assert_returned(&self, expected: impl Serialize) -> &Self {
        let expected = serde_json::to_value(expected).unwrap_or(Value::Null);
        let returned = self
            .effects
            .get("returns")
            .and_then(Value::as_array)
            .and_then(|returns| returns.last());
        assert_eq!(
            returned,
            Some(&expected),
            "expected the call to return {expected}{}",
            self.context()
        );
        self
    }

    /// Asserts the status of the last response.
    #[track_caller]
    pub fn assert_status(&self, status: u16) -> &Self {
        assert_eq!(
            self.status.as_u16(),
            status,
            "unexpected status{}",
            self.context()
        );
        self
    }

    /// Asserts that the last response succeeded.
    #[track_caller]
    pub fn assert_ok(&self) -> &Self {
        assert!(
            self.status.is_success(),
            "expected a successful response{}",
            self.context()
        );
        self
    }

    /// Asserts that the last response was `403 Forbidden`.
    #[track_caller]
    pub fn assert_forbidden(&self) -> &Self {
        self.assert_status(403)
    }

    /// Asserts that the last response was `404 Not Found`.
    #[track_caller]
    pub fn assert_not_found(&self) -> &Self {
        self.assert_status(404)
    }
}

/// Whether an event's parameters include `expected`: each parameter of a map by its name, each
/// of a list by its position, as PHP's `array_intersect_key` compares them.
fn has_params(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => expected
            .iter()
            .all(|(name, value)| actual.get(name) == Some(value)),
        (Value::Array(actual), Value::Array(expected)) => expected
            .iter()
            .enumerate()
            .all(|(position, value)| actual.get(position) == Some(value)),
        _ => actual == expected,
    }
}

/// The value at a dotted path.
fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |value, segment| match value {
            Value::Object(entries) => entries.get(segment),
            // A place in a list is spelled one way, as the server reads it from the page...
            Value::Array(items) => {
                crate::value::position(segment).and_then(|index| items.get(index))
            }
            _ => None,
        })
}

fn contains(html: &str, text: &str) -> bool {
    html.contains(&crate::html::escape(text)) || html.contains(text)
}

/// The HTML without the `wire:snapshot` and `wire:effects` attributes, whose JSON would match
/// almost any text.
fn strip_initial_data(html: &str) -> String {
    let mut result = html.to_owned();
    for attribute in [" wire:snapshot=\"", " wire:effects=\""] {
        while let Some(start) = result.find(attribute) {
            let value = start + attribute.len();
            let Some(end) = result[value..].find('"') else {
                break;
            };
            result.replace_range(start..value + end + 1, "");
        }
    }
    result
}

fn excerpt(text: &str) -> String {
    const LIMIT: usize = 2000;
    if text.len() <= LIMIT {
        return text.to_owned();
    }
    let mut end = LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

impl LivewireConfig {
    fn current_in(app: &Application) -> Self {
        app.config().get::<Self>().cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_data_is_left_out_of_what_tests_see() {
        let html = r#"<div wire:snapshot="{&quot;count&quot;:1}" wire:effects="[]" wire:id="a">Count: 1</div>"#;
        assert_eq!(
            strip_initial_data(html),
            r#"<div wire:id="a">Count: 1</div>"#
        );
    }

    #[test]
    fn an_event_has_the_params_it_was_given_among_its_own() {
        let params = json!({ "name": "bar", "game": "baz" });
        assert!(has_params(&params, &json!({ "name": "bar" })));
        assert!(has_params(
            &params,
            &json!({ "game": "baz", "name": "bar" })
        ));
        assert!(!has_params(&params, &json!({ "name": "baz" })));
        assert!(!has_params(&params, &json!({ "games": "baz" })));
        assert!(has_params(&json!(["bar", "baz"]), &json!(["bar"])));
        assert!(!has_params(&json!(["bar"]), &json!(["bar", "baz"])));
        assert!(!has_params(&json!(["baz", "bar"]), &json!(["bar"])));
        assert!(has_params(&json!({}), &json!({})));
    }

    #[test]
    fn paths_reach_into_lists_and_maps() {
        let data = json!({"form": {"items": [{"name": "a"}]}});
        assert_eq!(lookup(&data, "form.items.0.name"), Some(&json!("a")));
        assert_eq!(lookup(&data, "form.items.1"), None);
    }
}
