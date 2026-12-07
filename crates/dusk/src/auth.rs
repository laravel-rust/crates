//! Logging users in and out, and asking who is logged in, through Dusk's routes.
//!
//! The routes exist only while the application runs with `APP_ENV=testing`. Each request
//! carries a one-time token for an action that the test registered in this process, so the
//! routes do nothing for anyone else. The action knows the user's type, which the routes
//! don't.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{LazyLock, Mutex, PoisonError};

use futures::future::BoxFuture;
use laravel::auth::{Auth, Authenticatable};
use laravel::axum::body::Body;
use laravel::axum::extract::{ConnectInfo, FromRequestParts};
use laravel::axum::http;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::routing::Params;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use crate::error::{Error, Result};
use crate::run::Run;

/// The name of the cookie that remembers a user, which logging out forgets.
const REMEMBER_COOKIE: &str = "remember_web";

type Action = Box<dyn FnOnce(Request) -> BoxFuture<'static, laravel::Result<Value>> + Send>;

enum Pending {
    Waiting(Action),
    Done(std::result::Result<Value, String>),
}

/// The actions waiting for their request, and the outcomes of those that ran, by token.
static ACTIONS: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(Mutex::default);

fn register(action: Action) -> String {
    let token = laravel::str::random(40);
    ACTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(token.clone(), Pending::Waiting(action));
    token
}

/// Run the action of `token` with `request`, and keep its outcome for the test.
async fn run(token: String, request: Request) -> laravel::Result<Value> {
    let action = {
        let mut actions = ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        match actions.remove(&token) {
            Some(Pending::Waiting(action)) => action,
            Some(done) => {
                actions.insert(token, done);
                laravel::abort!(404);
            }
            None => laravel::abort!(404),
        }
    };

    let outcome = action(request).await;
    let kept = match &outcome {
        Ok(value) => Ok(value.clone()),
        Err(error) => Err(format!("{error:#}")),
    };
    ACTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(token, Pending::Done(kept));

    outcome
}

/// What the action of `token` did, once. `None` when it didn't run, and forgets it either way.
fn outcome(token: &str) -> Option<std::result::Result<Value, String>> {
    match ACTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(token)
    {
        Some(Pending::Done(outcome)) => Some(outcome),
        _ => None,
    }
}

/// `GET /_dusk/login/{token}`.
pub(crate) async fn login_route(
    Params(token): Params<String>,
    request: Request,
) -> laravel::Result<&'static str> {
    run(token, request).await?;
    Ok("")
}

/// `GET /_dusk/logout/{token}`.
pub(crate) async fn logout_route(
    Params(token): Params<String>,
    request: Request,
) -> laravel::Result<Response> {
    let remembered = request.cookie(REMEMBER_COOKIE).is_some();
    run(token, request).await?;

    Ok(if remembered {
        "".without_cookie(REMEMBER_COOKIE)
    } else {
        "".into_response()
    })
}

/// `GET /_dusk/user/{token}`.
pub(crate) async fn user_route(
    Params(token): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(run(token, request).await?))
}

/// The `Auth` of a request, for user type `U`.
async fn auth<U: Authenticatable>(request: Request) -> laravel::Result<Auth<U>> {
    let (mut parts, _) = request.into_http().into_parts();
    Auth::<U>::from_request_parts(&mut parts, &()).await
}

/// The path of Dusk's route `name` for `token`.
fn route(run: &Run, name: &str, token: &str) -> String {
    format!("/{}/{name}/{token}", run.window.config.path)
}

/// What went wrong when an action didn't report back.
fn not_run(run: &Run) -> Error {
    Error::failed(format!(
        "Dusk's routes under /{} didn't answer. Register DuskServiceProvider, and run the tests with APP_ENV=testing.",
        run.window.config.path
    ))
}

/// Visit Dusk's route `name` with an action, and return what the action did.
async fn visit(run: &Run, name: &str, action: Action) -> Result<Value> {
    let token = register(action);
    let visited = run.visit(&route(run, name, &token)).await;
    let outcome = outcome(&token);
    visited?;

    match outcome {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(Error::failed(error)),
        None => Err(not_run(run)),
    }
}

/// Send the browser's cookies to Dusk's route `name` with an action, without the browser,
/// and return what the action did.
async fn ask(run: &Run, name: &str, action: Action) -> Result<Value> {
    let token = register(action);
    let cookies = run
        .cookies()
        .await?
        .into_iter()
        .map(|cookie| format!("{}={}", cookie.name, cookie.value))
        .collect::<Vec<_>>()
        .join("; ");
    let base = run.window.server.base_url();
    let host = match base.port() {
        Some(port) => format!("{}:{port}", base.host_str().unwrap_or("127.0.0.1")),
        None => base.host_str().unwrap_or("127.0.0.1").to_owned(),
    };

    let mut request = http::Request::builder()
        .method("GET")
        .uri(route(run, name, &token))
        .header(http::header::HOST, host)
        .header(http::header::ACCEPT, "application/json");
    if !cookies.is_empty() {
        request = request.header(http::header::COOKIE, cookies);
    }
    let mut request = request
        .body(Body::empty())
        .map_err(|error| Error::failed(error.to_string()))?;
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))));

    let response = run
        .window
        .app
        .clone()
        .into_router()
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {});
    let status = response.status();

    match outcome(&token) {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(Error::failed(error)),
        None if status == http::StatusCode::NOT_FOUND => Err(not_run(run)),
        None => Err(Error::failed(format!(
            "Dusk's route answered with a {status} response."
        ))),
    }
}

pub(crate) async fn login<U: Authenticatable>(run: &Run, user: U) -> Result<()> {
    let action: Action = Box::new(move |request| {
        Box::pin(async move {
            let auth = auth::<U>(request).await?;
            auth.login(&user).await?;
            Ok(Value::Null)
        })
    });

    visit(run, "login", action).await.map(|_| ())
}

pub(crate) async fn logout(run: &Run) -> Result<()> {
    let action: Action = Box::new(|request: Request| {
        Box::pin(async move {
            request.session()?.invalidate()?;
            Ok(Value::Null)
        })
    });

    visit(run, "logout", action).await.map(|_| ())
}

pub(crate) async fn assert_authenticated(run: &Run, authenticated: bool) -> Result<()> {
    let action: Action = Box::new(|request: Request| {
        Box::pin(async move { Ok(json!(request.authenticated().await?)) })
    });

    let actual = ask(run, "user", action).await? == Value::Bool(true);
    match (authenticated, actual) {
        (true, false) => Err(Error::failed("The user is not authenticated.")),
        (false, true) => Err(Error::failed("The user is unexpectedly authenticated.")),
        _ => Ok(()),
    }
}

pub(crate) async fn assert_authenticated_as<U: Authenticatable>(run: &Run, user: U) -> Result<()> {
    let expected =
        serde_json::to_value(user.auth_id()).map_err(|error| Error::failed(error.to_string()))?;
    let action: Action = Box::new(|request: Request| {
        Box::pin(async move {
            let auth = auth::<U>(request).await?;
            Ok(json!(auth.id().await?))
        })
    });

    let actual = ask(run, "user", action).await?;
    if actual == expected {
        return Ok(());
    }
    Err(Error::failed(if actual.is_null() {
        format!("The user is not authenticated, but expected user [{expected}].")
    } else {
        format!(
            "The currently authenticated user is [{actual}], not the expected user [{expected}]."
        )
    }))
}
