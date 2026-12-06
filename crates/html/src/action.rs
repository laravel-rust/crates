//! The address a form is sent to.

use std::borrow::Cow;

/// What [`Builder::form`](crate::Builder::form) takes as the address a form is sent to: text,
/// or `None` for a form that is sent to the address it's shown at.
///
/// The text may be borrowed or owned, so what `format!` and
/// [`route!`](https://laravel.com/rust/docs/urls#urls-for-routes) return goes in as it is.
///
/// ```
/// use laravel_html::html;
///
/// let html = html();
/// let post = 7;
///
/// assert_eq!(
///     html.form("GET", "/posts")?.to_string(),
///     r#"<form method="GET" action="/posts"></form>"#
/// );
/// assert_eq!(
///     html.form("GET", format!("/posts/{post}"))?.to_string(),
///     r#"<form method="GET" action="/posts/7"></form>"#
/// );
/// assert_eq!(
///     html.form("GET", None)?.to_string(),
///     r#"<form method="GET"></form>"#
/// );
/// # Ok::<(), laravel::Error>(())
/// ```
///
/// An address that may not be there is an `Option<&str>`, which `as_deref()` makes from an
/// `Option<String>`.
pub trait IntoAction {
    /// The address, or `None` to leave the `action` attribute out.
    fn into_action(self) -> Option<String>;
}

impl IntoAction for &str {
    fn into_action(self) -> Option<String> {
        Some(self.to_owned())
    }
}

impl IntoAction for String {
    fn into_action(self) -> Option<String> {
        Some(self)
    }
}

impl IntoAction for &String {
    fn into_action(self) -> Option<String> {
        Some(self.clone())
    }
}

impl IntoAction for Cow<'_, str> {
    fn into_action(self) -> Option<String> {
        Some(self.into_owned())
    }
}

// The one implementation for an `Option`, so that a bare `None` needs no type.
impl IntoAction for Option<&str> {
    fn into_action(self) -> Option<String> {
        self.map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_an_action_borrowed_or_owned() {
        let owned = String::from("/posts");

        assert_eq!("/posts".into_action().as_deref(), Some("/posts"));
        assert_eq!((&owned).into_action().as_deref(), Some("/posts"));
        assert_eq!(
            Cow::Borrowed("/posts").into_action().as_deref(),
            Some("/posts")
        );
        assert_eq!(Some("/posts").into_action().as_deref(), Some("/posts"));
        assert_eq!(owned.into_action().as_deref(), Some("/posts"));
    }

    #[test]
    fn none_is_no_action() {
        assert_eq!(None::<&str>.into_action(), None);
    }
}
