//! Where a builder finds old input, the model and the CSRF token.

use std::sync::Arc;

use laravel::context::Context;
use laravel::http::Request;
use serde_json::{Map, Value};

use crate::values::{self, Sent};

/// The session key the framework flashes a form's input under.
const OLD_INPUT: &str = "_old_input";

/// The field that says which form of a page was sent, as the framework reads it to keep the
/// errors of several forms apart.
pub(crate) const FORM: &str = "_form";

/// Where a [`Builder`](crate::Builder) finds what fills a form: the input of a form that came
/// back with errors, the model the form edits, and the session's CSRF token.
///
/// There are two: [`Snapshot`], which a handler makes from the request, and
/// [`TemplateScope`](crate::TemplateScope), which the template functions use. You don't
/// implement this trait yourself. You name it to write a method that works with either
/// builder:
///
/// ```
/// use laravel_html::{Builder, Div, Source, html};
///
/// fn field<S: Source>(html: &Builder<S>, name: &str, label: &str) -> Div {
///     html.div((html.label(label).for_(name), html.text(name)))
/// }
///
/// assert_eq!(
///     field(&html(), "city", "City").to_string(),
///     r#"<div><label for="city">City</label><input type="text" name="city" id="city"></div>"#
/// );
/// ```
pub trait Source: sealed::Sealed {
    /// Whether the form the builder is for was sent and came back with errors.
    #[doc(hidden)]
    fn came_back(&self) -> bool;

    /// What the form that came back sent at a dot-notation path.
    #[doc(hidden)]
    fn sent(&self, path: &str) -> Sent;

    /// The model the fields are filled in from.
    #[doc(hidden)]
    fn bound_model(&self) -> Option<&Value>;

    /// The session's CSRF token.
    #[doc(hidden)]
    fn token(&self) -> laravel::Result<String>;

    /// The name of the form the builder is for, on a page with several.
    #[doc(hidden)]
    fn form(&self) -> Option<&str>;
}

pub(crate) mod sealed {
    pub trait Sealed {}
}

/// What a handler's builder fills forms from: a copy of the request's old input and CSRF
/// token, and the model you bind.
///
/// [`Builder::for_request`](crate::Builder::for_request) makes one from a request. It owns what
/// it copied, so the builder can be kept across an `await` and moved to another task.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    old_input: Option<Arc<Map<String, Value>>>,
    token: Option<String>,
    model: Option<Arc<Value>>,
    form: Option<String>,
}

impl Snapshot {
    pub(crate) fn of(request: &Request) -> Self {
        let session = request.session().ok();

        Self {
            old_input: session
                .and_then(|session| session.get::<Map<String, Value>>(OLD_INPUT))
                .map(Arc::new),
            token: session
                .map(laravel::session::Session::token)
                .filter(|token| !token.is_empty()),
            model: None,
            form: None,
        }
    }

    pub(crate) fn with_old_input(mut self, input: Value) -> Self {
        self.old_input = match input {
            Value::Object(input) => Some(Arc::new(input)),
            _ => None,
        };
        self
    }

    pub(crate) fn with_token(mut self, token: String) -> Self {
        self.token = Some(token);
        self
    }

    pub(crate) fn with_model(mut self, model: Option<Value>) -> Self {
        self.model = model.map(Arc::new);
        self
    }

    pub(crate) fn with_form(mut self, form: Option<String>) -> Self {
        self.form = form.filter(|form| !form.is_empty());
        self
    }

    /// The old input, when it is this builder's form that came back.
    fn returned(&self) -> Option<&Map<String, Value>> {
        let input = self
            .old_input
            .as_deref()
            .filter(|input| !input.is_empty())?;
        let sent_by = input.get(FORM).and_then(Value::as_str);

        (sent_by == self.form.as_deref()).then_some(input)
    }
}

impl sealed::Sealed for Snapshot {}

impl Source for Snapshot {
    fn came_back(&self) -> bool {
        self.returned().is_some()
    }

    fn sent(&self, path: &str) -> Sent {
        self.returned()
            .map_or(Sent::Nothing, |input| values::sent(input, path))
    }

    fn bound_model(&self) -> Option<&Value> {
        self.model.as_deref()
    }

    fn token(&self) -> laravel::Result<String> {
        if let Some(token) = &self.token {
            return Ok(token.clone());
        }

        // Outside a request there's no session to ask, and asking would panic.
        if Context::current().is_none() {
            return Err(laravel::Error::msg(
                "a form's CSRF token needs a session: build the form with `HtmlBuilder::for_request` in a route of the `web` group, or give the builder a token with `csrf_token`",
            ));
        }

        laravel::session::csrf_token()
    }

    fn form(&self) -> Option<&str> {
        self.form.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_snapshot_without_old_input_has_none() {
        let snapshot = Snapshot::default();

        assert!(!snapshot.came_back());
        assert_eq!(snapshot.sent("name"), Sent::Nothing);
        assert_eq!(snapshot.bound_model(), None);
        assert_eq!(snapshot.form(), None);
    }

    #[test]
    fn old_input_is_read_by_path() {
        let snapshot = Snapshot::default().with_old_input(json!({
            "name": "Taylor",
            "contact": { "email": "t@example.com" },
            "tags": ["a", "b"],
            "empty": null
        }));

        assert!(snapshot.came_back());
        assert_eq!(snapshot.sent("name"), Sent::Value(json!("Taylor")));
        assert_eq!(
            snapshot.sent("contact.email"),
            Sent::Value(json!("t@example.com"))
        );
        assert_eq!(snapshot.sent("tags"), Sent::Value(json!(["a", "b"])));
        assert_eq!(snapshot.sent("tags.1"), Sent::Value(json!("b")));
        assert_eq!(snapshot.sent("missing"), Sent::Nothing);
        assert_eq!(snapshot.sent("empty"), Sent::Empty);
        assert_eq!(snapshot.sent("name.first"), Sent::Nothing);
    }

    #[test]
    fn old_input_that_isnt_a_map_or_is_empty_counts_as_none() {
        assert!(!Snapshot::default().with_old_input(json!([1])).came_back());
        assert!(!Snapshot::default().with_old_input(json!({})).came_back());
    }

    #[test]
    fn old_input_belongs_to_the_form_that_sent_it() {
        let unnamed = json!({ "email": "a@example.com" });
        let login = json!({ "_form": "login", "email": "b@example.com" });

        // A builder without a form takes input that names no form.
        let plain = Snapshot::default();
        assert!(plain.clone().with_old_input(unnamed.clone()).came_back());
        assert!(!plain.clone().with_old_input(login.clone()).came_back());
        assert_eq!(
            plain.with_old_input(login.clone()).sent("email"),
            Sent::Nothing
        );

        // A builder for a form takes the input of that form alone.
        let named = Snapshot::default().with_form(Some(String::from("login")));
        assert_eq!(named.form(), Some("login"));
        assert!(named.clone().with_old_input(login.clone()).came_back());
        assert_eq!(
            named.clone().with_old_input(login).sent("email"),
            Sent::Value(json!("b@example.com"))
        );
        assert!(!named.clone().with_old_input(unnamed).came_back());
        assert!(
            !named
                .with_old_input(json!({ "_form": "register", "email": "c@example.com" }))
                .came_back()
        );

        // An empty name is no name.
        assert_eq!(
            Snapshot::default().with_form(Some(String::new())).form(),
            None
        );
    }

    #[test]
    fn a_given_token_is_used_as_it_is() {
        let snapshot = Snapshot::default().with_token(String::from("abc"));

        assert_eq!(snapshot.token().unwrap(), "abc");
    }

    #[test]
    fn without_a_token_or_a_request_there_is_an_error_to_read() {
        let error = Snapshot::default().token().unwrap_err();

        assert!(error.to_string().contains("needs a session"), "{error}");
    }
}
