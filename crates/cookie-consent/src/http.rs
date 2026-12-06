use laravel::cookie::Cookie;
use laravel::event::Event;
use laravel::http::{Json, Next, Redirect, Request, Response, middleware};
use serde_json::json;

use crate::{Consent, CookieConsentConfig};

/// Dispatched when a visitor answers the banner or takes their answer back.
///
/// Listen for it to keep a record of consent, or to react to it on the server.
#[derive(Debug, Clone, PartialEq, Eq, Event)]
pub struct ConsentAnswered {
    /// The new answer. [`Consent::Unanswered`] means the visitor took their answer back.
    pub consent: Consent,
    /// What the visitor had answered before.
    pub previous: Consent,
}

/// What the banner's form sends.
#[laravel::input]
struct Answer {
    #[serde(default)]
    answer: Option<String>,
}

/// Gives every view of the request a `cookie_consent` variable: whether to show the banner,
/// what the visitor answered, and the banner's texts.
///
/// The service provider adds it to the `web` middleware group.
#[middleware]
pub async fn share_cookie_consent(request: Request, next: Next) -> Response {
    {
        let config = laravel::config();

        if let Some(config) = config.get::<CookieConsentConfig>() {
            laravel::view::share("cookie_consent", config.view_data(config.consent(&request)));
        }
    }

    next.run(request).await
}

/// The handler of the route the banner posts to. It stores the visitor's answer in the
/// consent cookie.
///
/// The form field `answer` is `agree`, `refuse`, or `reset` to take an answer back. Without
/// the field the visitor agrees. A script that asks for JSON gets
/// `{"consent": "agreed"}` back, and a plain form submission is redirected to the page it
/// came from.
///
/// # Errors
///
/// Fails with a `422` when `answer` is something else.
pub async fn answer(request: Request) -> laravel::Result<Response> {
    let config = {
        let config = laravel::config();

        match config.get::<CookieConsentConfig>() {
            Some(config) => config.clone(),
            None => laravel::abort!(404),
        }
    };

    let input: Answer = request.parse()?;
    let consent = match input.answer.as_deref() {
        None | Some("agree") => Consent::Agreed,
        Some("refuse") => Consent::Refused,
        Some("reset") => Consent::Unanswered,
        Some(_) => laravel::abort!(422),
    };
    let previous = config.consent(&request);

    let event = ConsentAnswered { consent, previous };

    // The visitor's answer stands, whatever a listener does with it.
    if let Err(error) = event.dispatch().await {
        laravel::report(error);
    }

    let response = if request.wants_json() {
        Response::new(Json(json!({ "consent": consent.as_str() })))
    } else {
        Response::new(Redirect::back())
    };

    Ok(match config.cookie(consent) {
        Some(cookie) => response.with_cookie(cookie),
        None => response.without_cookie(Cookie::new(config.cookie_name, "").path("/")),
    })
}
