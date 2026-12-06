//! The OAuth 2.0 web server flow: send people to Salesforce, and take them back.

use std::collections::HashMap;
use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::http::{Redirect, Request};
use laravel::session::Session;
use ring::digest::{SHA256, digest};
use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::Error;
use crate::client::Salesforce;
use crate::storage::{PendingLogin, current_session, with_session};
use crate::token::Token;

/// A sign-in through Salesforce, which [`authorize`](crate::authorize) starts. Its
/// [`redirect`](Self::redirect) sends the person to Salesforce.
///
/// ```no_run
/// use laravel::http::Redirect;
///
/// pub async fn connect() -> laravel::Result<Redirect> {
///     Ok(laravel_salesforce::authorize()
///         .login_url("https://test.salesforce.com")
///         .scope("api refresh_token")
///         .redirect_after("/settings/salesforce")
///         .redirect()?)
/// }
/// ```
#[must_use = "a sign-in does nothing until it redirects"]
pub struct PendingAuthorization {
    client: Option<Salesforce>,
    login_url: Option<String>,
    scope: Option<String>,
    prompt: Option<String>,
    login_hint: Option<String>,
    redirect: Option<String>,
    data: Option<Value>,
}

impl fmt::Debug for PendingAuthorization {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingAuthorization")
            .field("login_url", &self.login_url)
            .field("scope", &self.scope)
            .field("prompt", &self.prompt)
            .field("login_hint", &self.login_hint)
            .field("redirect", &self.redirect)
            .finish_non_exhaustive()
    }
}

/// A finished sign-in, which the callback returns.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Authorized {
    /// The token Salesforce issued. It is stored already.
    pub token: Token,
    /// What [`PendingAuthorization::data`] kept for the callback, as Forrest's `stateOptions`.
    pub data: Option<Value>,
    /// Where [`PendingAuthorization::redirect_after`] said to go next.
    pub redirect: Option<String>,
}

impl PendingAuthorization {
    pub(crate) fn new(client: Option<Salesforce>) -> Self {
        Self {
            client,
            login_url: None,
            scope: None,
            prompt: None,
            login_hint: None,
            redirect: None,
            data: None,
        }
    }

    /// Sign in at this server in place of `SF_LOGIN_URL`, such as `https://test.salesforce.com`
    /// for a sandbox.
    pub fn login_url(mut self, url: impl Into<String>) -> Self {
        self.login_url = Some(url.into().trim_end_matches('/').to_owned());
        self
    }

    /// Ask for these scopes, separated by spaces, in place of `SF_SCOPE`.
    pub fn scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    /// Ask Salesforce to prompt the person, such as with `login` or `consent`, in place of
    /// `SF_PROMPT`.
    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = Some(prompt.into());
        self
    }

    /// Fill in the username on Salesforce's login page.
    pub fn login_hint(mut self, username: impl Into<String>) -> Self {
        self.login_hint = Some(username.into());
        self
    }

    /// Where to go after the callback, kept in the session until then. The callback route goes
    /// there; your own callback reads it from [`Authorized::redirect`]. Only a path in your
    /// application, such as `/settings`, is kept.
    pub fn redirect_after(mut self, path: impl Into<String>) -> Self {
        let path = path.into();
        self.redirect = is_local_path(&path).then_some(path);
        self
    }

    /// Keep a value for the callback, as Forrest's `stateOptions`. It stays in the session and
    /// doesn't travel through Salesforce.
    ///
    /// # Panics
    ///
    /// Panics when the value can't be written as JSON.
    pub fn data(mut self, data: impl Serialize) -> Self {
        self.data = Some(serde_json::to_value(data).expect("the data can't be written as JSON"));
        self
    }

    /// The address of Salesforce's authorization page for this sign-in, with the session's
    /// state and code challenge, which are kept in the session for the callback.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NoSession`] outside the `web` group, and with
    /// [`Error::MissingConfig`] without a consumer key.
    pub fn url(self) -> Result<String, Error> {
        let client = self.client.clone().ok_or(Error::ProviderNotRegistered)?;
        let session = current_session()?;

        if let Some(org) = client.fake_org() {
            let login = self.pending(&client, "fake-state".to_owned(), None);
            client.put_pending(&session, &login);
            return Ok(org.authorization_url(&login));
        }

        let config = client.config();
        let key = config
            .consumer_key
            .as_deref()
            .ok_or(Error::MissingConfig("SF_CONSUMER_KEY"))?;
        let verifier = config.pkce.then(|| laravel::str::random(64));
        let login = self.pending(&client, laravel::str::random(40), verifier);

        let mut url = Url::parse(&config.authorize_url(&login.login_url)).map_err(|error| {
            Error::InvalidConfig(format!("`SF_LOGIN_URL` isn't a URL ({error})"))
        })?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", key)
                .append_pair("redirect_uri", &login.callback_url)
                .append_pair("state", &login.state);

            if let Some(scope) = self.scope.as_deref().or(config.scope.as_deref()) {
                query.append_pair("scope", scope);
            }
            if let Some(prompt) = self.prompt.as_deref().or(config.prompt.as_deref()) {
                query.append_pair("prompt", prompt);
            }
            if let Some(display) = config.display.as_deref() {
                query.append_pair("display", display);
            }
            if config.immediate {
                query.append_pair("immediate", "true");
            }
            if let Some(hint) = self.login_hint.as_deref() {
                query.append_pair("login_hint", hint);
            }
            if let Some(verifier) = login.verifier.as_deref() {
                query.append_pair("code_challenge", &challenge(verifier));
            }
        }

        client.put_pending(&session, &login);

        Ok(url.into())
    }

    /// Send the person to Salesforce to sign in.
    ///
    /// # Errors
    ///
    /// Fails as [`url`](Self::url) does.
    pub fn redirect(self) -> Result<Redirect, Error> {
        Ok(Redirect::to(self.url()?))
    }

    fn pending(
        &self,
        client: &Salesforce,
        state: String,
        verifier: Option<String>,
    ) -> PendingLogin {
        let config = client.config();

        PendingLogin {
            state,
            verifier,
            login_url: self
                .login_url
                .clone()
                .unwrap_or_else(|| config.login_url.clone()),
            callback_url: config.callback_url(),
            redirect: self.redirect.clone(),
            data: self.data.clone(),
        }
    }
}

impl Salesforce {
    /// A sign-in through Salesforce with the web server flow.
    pub fn authorize(&self) -> PendingAuthorization {
        PendingAuthorization::new(Some(self.clone()))
    }

    /// Finish a sign-in on the callback route: check that the callback belongs to a sign-in
    /// this session started, trade the code for a token, and keep the token.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Denied`] when the person cancelled, [`Error::InvalidState`] when
    /// the callback doesn't belong to a sign-in this session started, [`Error::Authentication`]
    /// when Salesforce reports an error or refuses the code, and [`Error::NoSession`] outside
    /// the `web` group.
    pub async fn callback(&self, request: &Request) -> Result<Authorized, Error> {
        let session = request.session().map_err(|_| Error::NoSession)?.clone();
        let query: HashMap<String, String> =
            url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                .into_owned()
                .collect();

        with_session(session.clone(), self.finish(&session, &query)).await
    }

    async fn finish(
        &self,
        session: &Session,
        query: &HashMap<String, String>,
    ) -> Result<Authorized, Error> {
        let login = self.pull_pending(session);

        if let Some(org) = self.fake_org() {
            if query
                .get("error")
                .is_some_and(|error| error == "access_denied")
            {
                return Err(Error::Denied);
            }
            return Ok(Authorized {
                token: org.connect(self),
                data: login.as_ref().and_then(|login| login.data.clone()),
                redirect: login.and_then(|login| login.redirect),
            });
        }

        if let Some(error) = query.get("error") {
            if error == "access_denied" {
                return Err(Error::Denied);
            }
            return Err(Error::Authentication {
                status: 400,
                error: error.clone(),
                description: query.get("error_description").cloned(),
            });
        }

        let login = login
            .filter(|login| {
                query
                    .get("state")
                    .is_some_and(|state| same(state.as_bytes(), login.state.as_bytes()))
            })
            .ok_or(Error::InvalidState)?;
        let code = query.get("code").ok_or(Error::InvalidState)?;

        let config = self.config();
        let key = config
            .consumer_key
            .as_deref()
            .ok_or(Error::MissingConfig("SF_CONSUMER_KEY"))?;
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", key),
            ("redirect_uri", login.callback_url.as_str()),
        ];
        if let Some(secret) = config.consumer_secret.as_deref() {
            form.push(("client_secret", secret));
        }
        if let Some(verifier) = login.verifier.as_deref() {
            form.push(("code_verifier", verifier));
        }

        let response = self
            .token_request(&config.token_url(&login.login_url), &form)
            .await?;
        let token = Token::issued(response, &login.login_url)?;
        let token = self.with_version(token).await?;
        self.save(&token).await?;

        tracing::debug!(
            target: "laravel_salesforce",
            instance = %token.instance_url,
            "Signed in to Salesforce through the web server flow"
        );

        Ok(Authorized {
            token,
            data: login.data,
            redirect: login.redirect,
        })
    }
}

/// The routes the provider adds to the `web` group for the web server flow. Register them
/// yourself, at paths of your own, with `SF_ROUTES=false`.
pub mod routes {
    use laravel::http::IntoResponse;
    use laravel::http::{Redirect, Request, Response};

    use super::is_local_path;
    use crate::client::Salesforce;

    /// `GET /salesforce/authenticate`: sends the person to Salesforce to sign in. A `redirect`
    /// query parameter with a path in your application, as in
    /// `/salesforce/authenticate?redirect=/reports`, is where the callback goes afterwards.
    ///
    /// For an Inertia visit, it answers `409` with `X-Inertia-Location`, so that the browser
    /// leaves with a full page load.
    ///
    /// # Errors
    ///
    /// Fails as [`PendingAuthorization::url`](super::PendingAuthorization::url) does.
    pub async fn authenticate(request: Request) -> laravel::Result<Response> {
        let client = Salesforce::require()?;
        let redirect: Option<String> =
            url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                .find(|(name, _)| name == "redirect")
                .map(|(_, value)| value.into_owned())
                .filter(|path| is_local_path(path));

        let mut authorization = client.authorize();
        if let Some(path) = redirect {
            authorization = authorization.redirect_after(path);
        }
        let url = authorization.url()?;

        if request.header("x-inertia").is_some() {
            return Ok(Redirect::to(url.clone())
                .status(409)
                .with_header("x-inertia-location", url)
                .into_response());
        }

        Ok(Redirect::to(url).into_response())
    }

    /// `GET /salesforce/callback`: finishes the sign-in, keeps the token, and goes where the
    /// sign-in said to, or to `SF_REDIRECT_TO`.
    ///
    /// # Errors
    ///
    /// Fails as [`Salesforce::callback`] does: `403` when the person cancelled or the sign-in
    /// expired, `502` when Salesforce refused the code.
    pub async fn callback(request: Request) -> laravel::Result<Redirect> {
        let client = Salesforce::require()?;
        let authorized = client.callback(&request).await?;

        Ok(Redirect::to(
            authorized
                .redirect
                .unwrap_or_else(|| client.config().redirect_to.clone()),
        ))
    }
}

/// The PKCE code challenge of a verifier: its SHA-256 digest, in URL-safe base64.
pub(crate) fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()))
}

/// Compare two values in a time that doesn't depend on where they differ.
fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0, |difference, (left, right)| difference | (left ^ right))
            == 0
}

/// Whether a path stays in the application: it starts with one `/` and has no backslash.
pub(crate) fn is_local_path(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//") && !path.contains('\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_challenge_is_the_verifiers_sha256_in_url_safe_base64() {
        // Computed apart from this crate, with Python's `hashlib` and `base64.urlsafe_b64encode`.
        assert_eq!(
            challenge("dBjftJeZ4CVP-1mB8kQUHwpVk8ZR3DjE_rUW-7qnn4E"),
            "wckEJBVLgdtIc6FyaAUl18jtIayjQCyJaXFqAzTyI_8"
        );
    }

    #[test]
    fn states_compare_in_full() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"abcd"));
    }

    #[test]
    fn only_paths_in_the_application_are_followed() {
        assert!(is_local_path("/reports?year=2026"));
        assert!(!is_local_path("//evil.example.com"));
        assert!(!is_local_path("https://evil.example.com"));
        assert!(!is_local_path("/\\evil.example.com"));
        assert!(!is_local_path("reports"));
    }
}
