//! Who may open the dashboard.
//!
//! An application that set no rule of its own is open to everyone in the `local` environment
//! and closed everywhere else. A rule set with
//! [`ObserveConfig::allow`](crate::ObserveConfig::allow) decides in every environment, `local`
//! included. A visitor who signed in with the access token is let in whatever the rule says.

use laravel::container::Inject;
use laravel::cookie::Cookie;
use laravel::http::{Json, Redirect, Request, Response};
use laravel::time::ToSpan;
use laravel::view::Html;
use serde_json::json;

use super::shell::{STAMP, page_headers};
use crate::record::ids;
use crate::store::Observe;

/// What the sign-in page may load and do: its own inline styles, the dashboard's icon, and
/// a form sent back to the application.
const FORM_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// The cookie that remembers a visitor who signed in with the access token.
const COOKIE: &str = "observe_access";

/// What the cookie holds for a token: not the token itself, and different for every token,
/// so changing the token signs everyone out.
pub(crate) fn pass(token: &str) -> String {
    ids::hash(&["observe-access", token])
}

/// Compare two secrets without stopping at the first difference.
fn same(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0, |different, (a, b)| different | (a ^ b))
            == 0
}

/// Whether this request may see the dashboard. The request is handed over to the
/// application's own check, so everything else a handler needs from it is read first.
pub(crate) async fn admits(observe: &Observe, request: Request) -> laravel::Result<bool> {
    if let Some(token) = &observe.config.token
        && request
            .cookie(COOKIE)
            .is_some_and(|held| same(&held, &pass(token)))
    {
        return Ok(true);
    }

    match observe.config.gate() {
        // The application's rule may look its user up: on the application's own database,
        // wherever Observe's tables are.
        Some(gate) => observe.outside(gate.check(request)).await,
        None => Ok(laravel::config().app.env.is_local()),
    }
}

/// The answer to a request for data that may not see the dashboard.
pub(crate) fn refused() -> Response {
    Response::new(Json(
        json!({ "message": "You do not have access to this dashboard." }),
    ))
    .with_status(403)
}

/// The answer to a request for a page that may not see the dashboard: the sign-in form
/// when there is a token to sign in with, and an explanation when there is none.
pub(crate) fn closed(observe: &Observe) -> Response {
    if observe.config.token.is_some() {
        return Response::new(Redirect::to(format!("{}/login", observe.config.base())));
    }

    // An application that decides in code who may open the dashboard has said no to this
    // visitor. Only an application that never decided gets told how to.
    let body = if observe.config.gate().is_some() {
        "<p>You don't have access to this dashboard. Sign in to the application with an account that may open it, then come back to this page.</p>"
    } else {
        "<p>Outside the <code>local</code> environment the dashboard opens only for visitors the application lets in.</p>\
         <p>Set <code>OBSERVE_TOKEN</code> to sign in with a secret, or call <code>allow</code> on <code>ObserveConfig</code> to decide in code who may open it.</p>"
    };

    Response::new(Html::raw(page(observe, "This dashboard is closed", body)))
        .with_status(403)
        .with_headers(page_headers(FORM_POLICY))
}

fn page(observe: &Observe, title: &str, body: &str) -> String {
    let icon = format!("{}/assets/{STAMP}/favicon.svg", observe.config.base());

    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex, nofollow\"><title>{title} - Observe</title><link rel=\"icon\" href=\"{icon}\" type=\"image/svg+xml\">\
         <style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#f2f7f5;color:#12231f;font:14px/1.5 system-ui,sans-serif}}\
         main{{max-width:26rem;margin:1.5rem;padding:1.5rem;background:#fff;border:1px solid #dae2de;border-radius:6px}}h1{{margin:0 0 .75rem;font-size:1.125rem}}\
         p{{margin:.5rem 0;color:#4a5954}}code{{font-size:.92em}}label{{display:block;margin:1rem 0 .25rem;font-weight:600}}\
         input{{width:100%;box-sizing:border-box;padding:.5rem;border:1px solid #b7c0bc;border-radius:3px;font:inherit}}\
         button{{margin-top:1rem;padding:.5rem .875rem;border:0;border-radius:3px;background:#12231f;color:#fff;font:inherit;font-weight:600;cursor:pointer}}\
         .error{{color:#b3202a}}@media (prefers-color-scheme:dark){{body{{background:#0c1615;color:#e6edea}}main{{background:#141f1e;border-color:#283433}}\
         p{{color:#a7b0ad}}input{{background:#1c2827;border-color:#43504f;color:inherit}}button{{background:#e6edea;color:#0c1615}}.error{{color:#f0787a}}}}</style>\
         </head><body><main><h1>{title}</h1>{body}</main></body></html>"
    )
}

fn form_page(observe: &Observe, wrong: bool) -> laravel::Result<String> {
    let field = laravel::session::csrf_field()?;
    let note = if wrong {
        "<p class=\"error\" role=\"alert\">That token is not right. Check <code>OBSERVE_TOKEN</code> and try again.</p>"
    } else {
        ""
    };

    Ok(page(
        observe,
        "Sign in to Observe",
        &format!(
            "<form method=\"post\" action=\"{}/login\">{field}{note}\
             <label for=\"token\">Access token</label>\
             <input id=\"token\" name=\"token\" type=\"password\" autocomplete=\"current-password\" required autofocus>\
             <button type=\"submit\">Sign in</button></form>",
            observe.config.base()
        ),
    ))
}

/// `GET {path}/login`: the form that asks for the access token.
///
/// # Errors
///
/// Fails when the session can't provide a token for the form.
pub async fn form(observe: Inject<Observe>) -> laravel::Result<Response> {
    if observe.config.token.is_none() {
        return Ok(closed(&observe));
    }

    Ok(Response::new(Html::raw(form_page(&observe, false)?))
        .with_headers(page_headers(FORM_POLICY)))
}

#[laravel::input]
struct SignIn {
    #[serde(default)]
    token: Option<String>,
}

/// `POST {path}/login`: check the token and remember the visitor.
///
/// # Errors
///
/// Fails when the form can't be read.
pub async fn sign_in(observe: Inject<Observe>, request: Request) -> laravel::Result<Response> {
    let Some(token) = &observe.config.token else {
        return Ok(closed(&observe));
    };

    let given: SignIn = request.parse()?;

    if !given.token.is_some_and(|given| same(given.trim(), token)) {
        return Ok(Response::new(Html::raw(form_page(&observe, true)?))
            .with_status(422)
            .with_headers(page_headers(FORM_POLICY)));
    }

    let cookie = Cookie::new(COOKIE, pass(token))
        .max_age(30.days())
        .path(observe.config.base().to_owned())
        .http_only(true);

    Ok(Response::new(Redirect::to(observe.config.base().to_owned())).with_cookie(cookie))
}

/// `POST {path}/logout`: forget the visitor.
pub async fn sign_out(observe: Inject<Observe>) -> Response {
    let base = observe.config.base().to_owned();

    Response::new(Redirect::to(format!("{base}/login")))
        .without_cookie(Cookie::new(COOKIE, "").path(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_compared_whole() {
        assert!(same("a-long-enough-token", "a-long-enough-token"));
        assert!(!same("a-long-enough-token", "a-long-enough-tokeN"));
        assert!(!same("short", "shorter"));
        assert!(same("", ""));
    }

    #[test]
    fn the_cookie_does_not_hold_the_token() {
        let held = pass("a-long-enough-token");

        assert_eq!(held.len(), 32);
        assert!(!held.contains("token"));
        assert_ne!(held, pass("another-long-token"));
    }
}
