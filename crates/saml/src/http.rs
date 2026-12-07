//! The routes: metadata, login, logout, the assertion consumer service and the single logout
//! service.

use laravel::axum::http::Method;
use laravel::axum::http::request::Parts;
use laravel::context::Context;
use laravel::http::{IntoResponse as _, Redirect, Request, Response, StatusCode};
use laravel::routing::Params;
use laravel::session::Session;
use laravel::time::ToSpan as _;
use laravel::view::Html;
use percent_encoding::percent_decode_str;

use crate::binding::{self, Kind};
use crate::config::Binding;
use crate::crypto::{DigestAlgorithm, hex};
use crate::error::{Error, Failure, Invalid};
use crate::events::{LogoutOrigin, RequestHandle, SamlLogin, SamlLogout};
use crate::idp::Idp;
use crate::messages::{self, AuthnOptions, STATUS_SUCCESS};
use crate::response::{self, Expected, attribute_maps};
use crate::state::{self, Saml, StoredLogin};
use crate::user::SamlUser;

/// The query parameter of the page that posts the identity provider's form again: the
/// framework's method spoofing (`SpoofMethods`) routes that second post as a `PUT`, to the
/// route of the same path in the `web` group.
const POSTED_AGAIN: &str = "_method";

/// A login request to an identity provider, made with [`Idp::login`]: the PHP package's
/// `Saml2Auth::login($returnTo, $parameters, $forceAuthn, $isPassive, $stay, $setNameIdPolicy)`.
#[derive(Debug, Clone)]
#[must_use]
pub struct LoginRequest {
    idp: Idp,
    return_to: Option<String>,
    options: AuthnOptions,
    parameters: Vec<(String, String)>,
}

impl Idp {
    /// Start a login at this identity provider. Send it with [`LoginRequest::send`].
    pub fn login(&self) -> LoginRequest {
        LoginRequest {
            idp: self.clone(),
            return_to: None,
            options: AuthnOptions::default(),
            parameters: Vec::new(),
        }
    }
}

impl LoginRequest {
    /// The page to come back to after logging in. It must be on this application: a path, or a
    /// URL with the application's host. Anything else is dropped.
    pub fn return_to(mut self, url: impl Into<String>) -> Self {
        self.return_to = Some(url.into());
        self
    }

    /// Ask the identity provider to authenticate the user again, even with a session there.
    pub fn force_authn(mut self, force: bool) -> Self {
        self.options.force_authn = force;
        self
    }

    /// Ask the identity provider not to show the user anything.
    pub fn is_passive(mut self, passive: bool) -> Self {
        self.options.is_passive = passive;
        self
    }

    /// Leave out the `NameIDPolicy`.
    pub fn without_name_id_policy(mut self) -> Self {
        self.options.skip_name_id_policy = true;
        self
    }

    /// Ask for this user: a `Subject` with this NameID.
    pub fn subject(mut self, name_id: impl Into<String>) -> Self {
        self.options.subject = Some(name_id.into());
        self
    }

    /// Add parameters to the identity provider's URL (HTTP-Redirect binding only).
    pub fn with<K: Into<String>, V: Into<String>>(
        mut self,
        parameters: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        self.parameters.extend(
            parameters
                .into_iter()
                .map(|(name, value)| (name.into(), value.into())),
        );
        self
    }

    /// Remember the request in the session and send the user to the identity provider: a
    /// redirect, or a page that posts the request with the HTTP-POST binding.
    ///
    /// # Errors
    ///
    /// Fails when the request can't be signed.
    pub fn send(self, session: &Session) -> Result<Response, Error> {
        let idp = self.idp.clone();
        let (endpoint, binding) = (
            idp.config().idp.sso_url.clone(),
            idp.config().idp.sso_binding,
        );
        let (relay_state, xml) = self.prepare(session);
        send(
            &idp,
            &endpoint,
            binding,
            Kind::Request,
            &xml,
            relay_state.as_deref(),
            idp.config().security.authn_requests_signed,
            &[],
        )
    }

    /// Remember the request in the session and return the identity provider's URL, for the
    /// HTTP-Redirect binding: PHP's `$stay = true`.
    ///
    /// # Errors
    ///
    /// Fails when the identity provider takes logins with HTTP-POST, or the request can't be
    /// signed.
    pub fn url(self, session: &Session) -> Result<String, Error> {
        let idp = self.idp.clone();
        if idp.config().idp.sso_binding != Binding::HttpRedirect {
            return Err(Error::config(
                idp.name(),
                "the identity provider takes logins with HTTP-POST, which has no URL",
            ));
        }
        let parameters = self.parameters.clone();
        let (relay_state, xml) = self.prepare(session);
        redirect_url(
            &idp,
            &idp.config().idp.sso_url,
            Kind::Request,
            &xml,
            relay_state.as_deref(),
            idp.config().security.authn_requests_signed,
            &parameters,
        )
    }

    fn prepare(self, session: &Session) -> (Option<String>, String) {
        let now = crate::time::now();
        let (id, xml) = messages::authn_request(&self.idp, &self.options, now);
        let lifetime = lifetime();
        state::remember_request(
            session,
            self.idp.name(),
            &id,
            now.saturating_add(lifetime),
            now,
        );
        if let Ok(saml) = Saml::current()
            && let Some(fake) = saml.fake()
        {
            fake.record_redirect(self.idp.name());
        }
        let relay_state = self.return_to.and_then(|url| safe_redirect(&url));
        (relay_state, xml)
    }
}

/// How long a request waits for its answer, in seconds.
fn lifetime() -> i64 {
    Saml::current().map_or(3600, |saml| {
        i64::try_from(saml.config().request_lifetime.as_secs()).unwrap_or(i64::MAX)
    })
}

fn redirect_url(
    idp: &Idp,
    endpoint: &str,
    kind: Kind,
    xml: &str,
    relay_state: Option<&str>,
    sign: bool,
    parameters: &[(String, String)],
) -> Result<String, Error> {
    let security = &idp.config().security;
    let signer = if sign {
        let key = idp
            .inner()
            .sp_key
            .as_ref()
            .ok_or_else(|| Error::config(idp.name(), "signing needs the SP private key"))?;
        Some((key, security.signature_algorithm))
    } else {
        None
    };
    binding::redirect_url(endpoint, kind, xml, relay_state, signer, parameters).map_err(|message| {
        Error::config(
            idp.name(),
            format!("the message couldn't be signed: {message}"),
        )
    })
}

/// Send a message to the identity provider with a binding.
#[allow(clippy::too_many_arguments)]
fn send(
    idp: &Idp,
    endpoint: &str,
    binding: Binding,
    kind: Kind,
    xml: &str,
    relay_state: Option<&str>,
    sign: bool,
    parameters: &[(String, String)],
) -> Result<Response, Error> {
    match binding {
        Binding::HttpRedirect => {
            let url = redirect_url(idp, endpoint, kind, xml, relay_state, sign, parameters)?;
            Ok(no_store(Redirect::to(url).into_response()))
        }
        Binding::HttpPost => {
            let xml = if sign {
                let security = &idp.config().security;
                let (Some(key), Some(certificate)) = (&idp.inner().sp_key, &idp.inner().sp_cert)
                else {
                    return Err(Error::config(
                        idp.name(),
                        "signing needs the SP private key and certificate",
                    ));
                };
                let id = crate::xml::parse_with(xml, crate::xml::Limits::LOCAL)
                    .ok()
                    .and_then(|document| document.root_element().attribute("ID").map(str::to_owned))
                    .unwrap_or_default();
                crate::xml::dsig::sign(
                    xml,
                    &id,
                    key,
                    Some(certificate),
                    security.signature_algorithm,
                    security.digest_algorithm,
                )
                .map_err(|message| {
                    Error::config(
                        idp.name(),
                        format!("the message couldn't be signed: {message}"),
                    )
                })?
            } else {
                xml.to_owned()
            };
            Ok(no_store(
                Html::raw(binding::post_form(
                    endpoint,
                    kind,
                    &xml,
                    relay_state,
                    csp_nonce().as_deref(),
                ))
                .into_response(),
            ))
        }
    }
}

fn no_store(response: Response) -> Response {
    response.with_header("cache-control", "no-store")
}

/// The request's Content Security Policy nonce, for the script of a page that posts a form.
fn csp_nonce() -> Option<String> {
    Context::current()
        .is_some()
        .then(laravel::view::csp_nonce)
        .flatten()
}

/// A URL that users may be redirected to, ready for a `Location` header: a path on this
/// application, or a URL whose origin is the application's (`APP_URL`). Protocol-relative
/// URLs, backslashes and control characters are refused, so a RelayState can't send users to
/// another site. Characters outside ASCII are percent-encoded.
pub(crate) fn safe_redirect(url: &str) -> Option<String> {
    if url.is_empty() || url.len() > 2048 || url.chars().any(|c| c.is_control() || c == '\\') {
        return None;
    }
    let allowed = if url.starts_with('/') {
        !url.starts_with("//")
    } else {
        let lower = url.to_ascii_lowercase();
        (lower.starts_with("https://") || lower.starts_with("http://"))
            && origin(url)
                .is_some_and(|origin| Some(origin) == self::origin(&laravel::config().app.url))
    };
    if !allowed {
        return None;
    }
    let mut encoded = String::with_capacity(url.len());
    for character in url.chars() {
        if character.is_ascii() {
            encoded.push(character);
        } else {
            let mut bytes = [0; 4];
            for byte in character.encode_utf8(&mut bytes).bytes() {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    Some(encoded)
}

/// `scheme://host:port` of an absolute URL, lower-cased.
fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(format!(
        "{}://{}",
        scheme.to_ascii_lowercase(),
        authority.to_ascii_lowercase()
    ))
}

/// The value of a query parameter.
fn query_value(request: &Request, name: &str) -> Option<String> {
    request.uri().query()?.split('&').find_map(|field| {
        let (key, value) = field.split_once('=').unwrap_or((field, ""));
        let key = key.replace('+', " ");
        let key = percent_decode_str(&key).decode_utf8().ok()?;
        if key != name {
            return None;
        }
        let value = value.replace('+', " ");
        percent_decode_str(&value)
            .decode_utf8()
            .ok()
            .map(|value| value.into_owned())
    })
}

/// Send the user to the error route with why it failed.
fn failed(saml: &Saml, idp: &str, invalid: &Invalid) -> Response {
    tracing::warn!(idp, error = invalid.code, reason = %invalid.reason, "A SAML message was refused");
    let failure = Failure {
        idp: idp.to_owned(),
        error: invalid.code.to_owned(),
        reason: invalid.reason.clone(),
    };
    no_store(
        Redirect::to(saml.config().error_route.clone())
            .with(state::FAILURE, failure)
            .into_response(),
    )
}

/// `GET {prefix}/{idp}/metadata`: the application's SAML metadata.
///
/// # Errors
///
/// Answers `404` for an unknown identity provider.
pub async fn metadata(Params(idp): Params<String>) -> laravel::Result<Response> {
    let idp = Saml::current()?.idp(&idp)?;
    let xml = idp.metadata()?;
    Ok((StatusCode::OK, xml)
        .into_response()
        .with_header("content-type", "text/xml; charset=utf-8"))
}

/// `GET {prefix}/{idp}/login?returnTo=...`: send the user to the identity provider.
///
/// # Errors
///
/// Answers `404` for an unknown identity provider.
pub async fn login(
    Params(idp): Params<String>,
    session: Session,
    request: Request,
) -> laravel::Result<Response> {
    let idp = Saml::current()?.idp(&idp)?;
    let mut login = idp.login();
    if let Some(return_to) = query_value(&request, "returnTo") {
        login = login.return_to(return_to);
    }
    Ok(login.send(&session)?)
}

/// `GET {prefix}/{idp}/logout?returnTo=...`: log the user out here, dispatching [`SamlLogout`],
/// and then at the identity provider, which answers at the `sls` route. Without single logout
/// there, or without a SAML login in this session, the user is logged out here only.
///
/// # Errors
///
/// Answers `404` for an unknown identity provider.
pub async fn logout(
    Params(idp): Params<String>,
    parts: Parts,
    session: Session,
    request: Request,
) -> laravel::Result<Response> {
    let saml = Saml::current()?;
    let idp = saml.idp(&idp)?;
    let return_to = query_value(&request, "returnTo").and_then(|url| safe_redirect(&url));
    let stored = state::stored_login(&session).filter(|login| login.idp == idp.name());

    // Out of the application first, so the user is logged out here even when the identity
    // provider never answers.
    if let Some(fake) = saml.fake() {
        fake.record_logout(idp.name());
    }
    session.forget(state::LOGIN);
    SamlLogout {
        idp: idp.name().to_owned(),
        name_id: stored.as_ref().map(|login| login.name_id.value.clone()),
        session_indexes: stored
            .as_ref()
            .and_then(|login| login.session_index.clone())
            .into_iter()
            .collect(),
        origin: LogoutOrigin::Application,
        request: RequestHandle::new(parts),
    }
    .dispatch()
    .await?;

    let slo_url = idp.config().idp.slo_url.clone();
    let (Some(slo_url), Some(stored), None) = (slo_url, stored, saml.fake()) else {
        let target = return_to.unwrap_or_else(|| saml.config().logout_route.clone());
        return Ok(no_store(Redirect::to(target).into_response()));
    };

    let now = crate::time::now();
    let (id, xml) = messages::logout_request(
        &idp,
        Some(&stored.name_id),
        stored.session_index.as_deref(),
        now,
    )?;
    state::remember_logout(&session, idp.name(), &id, now.saturating_add(lifetime()));
    let sign = idp.config().security.logout_request_signed;
    Ok(send(
        &idp,
        &slo_url,
        idp.config().idp.slo_binding,
        Kind::Request,
        &xml,
        return_to.as_deref(),
        sign,
        &[],
    )?)
}

/// Answer the identity provider's cross-site `POST` with a page that posts the same message
/// again, to the same path, from the application's own site.
///
/// Browsers don't send a `SameSite=Lax` session cookie with a `POST` from another site, but do
/// with this second one, which the framework's method spoofing routes as a `PUT` to the route
/// of the same path in the `web` group. So nothing is kept between the two: the posted message
/// only goes back to the browser that posted it. A page rather than a redirect, because a
/// redirect turns the `POST` into a `GET`, whose URL can't hold the message.
///
/// Only a form with exactly one `SAMLResponse` or `SAMLRequest`, which decodes to a message no
/// larger than the limit, gets the page. Anything else is answered `400` here, where there is no
/// session to report it in.
async fn post_again(idp: String, request: Request) -> laravel::Result<Response> {
    let saml = Saml::current()?;
    let idp = saml.idp(&idp)?;
    if query_value(&request, POSTED_AGAIN).is_some() {
        // The page's own post came back to this route, so method spoofing didn't route it:
        // posting it again would never end.
        tracing::warn!(
            idp = idp.name(),
            "A SAML form posted again by the application reached the POST route; method spoofing (SpoofMethods) must run for the SAML routes"
        );
        return Err(laravel::abort(400));
    }
    let body = request
        .content()
        .and_then(|content| std::str::from_utf8(content).ok())
        .unwrap_or_default();
    let received = match binding::read_post(body, idp.inner().limits.bytes) {
        Ok(received) => received,
        Err(invalid) => {
            tracing::warn!(idp = idp.name(), error = invalid.code, reason = %invalid.reason, "A posted SAML form was refused");
            return Err(laravel::abort(400));
        }
    };

    let action = format!("{}?{POSTED_AGAIN}=PUT", request.uri().path());
    let page = binding::post_form(
        &action,
        received.kind,
        &received.xml,
        received.relay_state.as_deref(),
        csp_nonce().as_deref(),
    );
    Ok(no_store(Html::raw(page).into_response()))
}

/// `POST {prefix}/{idp}/acs`: the identity provider's page posts its response here, from its
/// own site, so without the session cookie. The answer is a page that posts the same form again
/// to the same path, as a `PUT` (see [`acs`]).
///
/// # Errors
///
/// Answers `404` for an unknown identity provider, and `400` for a form without one SAML
/// message of the allowed size.
pub async fn acs_post(Params(idp): Params<String>, request: Request) -> laravel::Result<Response> {
    post_again(idp, request).await
}

/// `PUT {prefix}/{idp}/acs`, posted again from the application's own page with the session
/// cookie: check the response, dispatch [`SamlLogin`], and redirect. `GET` logs in the fake's
/// user in tests, and is refused otherwise.
///
/// # Errors
///
/// Answers `404` for an unknown identity provider, and with a listener's error when it refuses
/// the login.
pub async fn acs(
    Params(idp): Params<String>,
    parts: Parts,
    session: Session,
    request: Request,
) -> laravel::Result<Response> {
    let saml = Saml::current()?;
    let idp = saml.idp(&idp)?;

    if let Some(fake) = saml.fake() {
        let Some(mut user) = fake.user(idp.name()) else {
            return Ok(failed(
                &saml,
                idp.name(),
                &Invalid::new(
                    "fake",
                    "the SAML fake has no user for this identity provider",
                ),
            ));
        };
        user.idp = idp.name().to_owned();
        return log_in(&saml, &idp, &session, parts, user, None).await;
    }

    if *request.method() != Method::PUT {
        return Ok(failed(
            &saml,
            idp.name(),
            &Invalid::new(
                "invalid_binding",
                "the response must be posted (HTTP-POST binding)",
            ),
        ));
    }

    // Decoding, parsing and checking take CPU time: off the async workers, a few at a time.
    let now = crate::time::now();
    let request_ids = state::pending_requests(&session, idp.name(), now);
    let body = request.content().cloned().unwrap_or_default();
    let checking = idp.clone();
    let permit = saml.check_permit().await?;
    let checked = laravel::task::spawn_blocking(move || {
        let _permit = permit;
        let received = binding::read_post(
            std::str::from_utf8(&body).unwrap_or_default(),
            checking.inner().limits.bytes,
        )?;
        if received.kind != Kind::Response {
            return Err(Invalid::new(
                "invalid_binding",
                "a SAMLRequest was posted to the assertion consumer service",
            ));
        }
        let expected = Expected {
            idp: &checking,
            request_ids: &request_ids,
            now,
        };
        let validated = response::validate(&received.xml, &expected)?;
        Ok((received.xml, received.relay_state, validated))
    })
    .await?;
    let (xml, relay_state, validated) = match checked {
        Ok(checked) => checked,
        Err(invalid) => return Ok(failed(&saml, idp.name(), &invalid)),
    };

    // Each assertion is used once, for as long as it could be replayed.
    let fingerprint = hex(&DigestAlgorithm::Sha256
        .digest(format!("{}\n{}", validated.issuer, validated.assertion_id).as_bytes()));
    let ttl = validated.replayable_until.saturating_sub(now).max(1);
    if !laravel::cache::add(
        &format!("saml2:assertion:{fingerprint}"),
        true,
        ttl.seconds(),
    )
    .await?
    {
        return Ok(failed(
            &saml,
            idp.name(),
            &Invalid::new(
                "replayed",
                format!(
                    "the assertion `{}` was already used",
                    crate::error::quoted(&validated.assertion_id)
                ),
            ),
        ));
    }
    if let Some(id) = &validated.in_response_to {
        state::forget_request(&session, idp.name(), id);
    }

    let (attributes, friendly_attributes) = attribute_maps(&validated.attributes);
    let name_id = validated.name_id.clone();
    let raw = saml.config().raw_assertion;
    let user = SamlUser {
        idp: idp.name().to_owned(),
        name_id: name_id
            .as_ref()
            .map(|name_id| name_id.value.clone())
            .unwrap_or_default(),
        name_id_format: name_id.as_ref().and_then(|name_id| name_id.format.clone()),
        name_qualifier: name_id
            .as_ref()
            .and_then(|name_id| name_id.name_qualifier.clone()),
        sp_name_qualifier: name_id
            .as_ref()
            .and_then(|name_id| name_id.sp_name_qualifier.clone()),
        session_index: validated.session_index.clone(),
        session_not_on_or_after: validated
            .session_not_on_or_after
            .and_then(|seconds| laravel::time::Timestamp::from_second(seconds).ok()),
        authn_instant: validated
            .authn_instant
            .and_then(|seconds| laravel::time::Timestamp::from_second(seconds).ok()),
        authn_context: validated.authn_context.clone(),
        attributes,
        friendly_attributes,
        issuer: validated.issuer.clone(),
        response_id: validated.response_id.clone(),
        assertion_id: validated.assertion_id.clone(),
        raw_assertion: raw.then(|| validated.assertion_xml.clone()),
        raw_response: raw.then_some(xml),
    };
    log_in(&saml, &idp, &session, parts, user, relay_state).await
}

/// Dispatch [`SamlLogin`], remember the login for logging out, and redirect.
async fn log_in(
    saml: &Saml,
    idp: &Idp,
    session: &Session,
    parts: Parts,
    user: SamlUser,
    relay_state: Option<String>,
) -> laravel::Result<Response> {
    let redirect_to = relay_state
        .and_then(|url| safe_redirect(&url))
        .or_else(|| {
            session
                .pull::<String>(state::INTENDED)
                .and_then(|url| safe_redirect(&url))
        })
        .unwrap_or_else(|| saml.config().login_route.clone());

    let stored = StoredLogin {
        idp: idp.name().to_owned(),
        name_id: messages::NameId {
            value: user.name_id.clone(),
            format: user.name_id_format.clone(),
            name_qualifier: user.name_qualifier.clone(),
            sp_name_qualifier: user.sp_name_qualifier.clone(),
        },
        session_index: user.session_index.clone(),
    };

    SamlLogin {
        idp: idp.name().to_owned(),
        user,
        redirect_to: redirect_to.clone(),
        request: RequestHandle::new(parts),
    }
    .dispatch()
    .await?;

    session.put(state::LOGIN, stored);
    Ok(no_store(Redirect::to(redirect_to).into_response()))
}

/// `POST {prefix}/{idp}/sls`: the identity provider's page posts logout messages here
/// (HTTP-POST), from its own site. The answer is a page that posts the same form again to the
/// same path, as a `PUT` (see [`sls`]).
///
/// # Errors
///
/// Answers `404` for an unknown identity provider, and `400` for a form without one SAML
/// message of the allowed size.
pub async fn sls_post(Params(idp): Params<String>, request: Request) -> laravel::Result<Response> {
    post_again(idp, request).await
}

/// What the `sls` route read, checked.
enum Logout {
    Request(messages::IncomingLogoutRequest, Option<String>),
    Response(messages::IncomingLogoutResponse, Option<String>),
}

/// `GET {prefix}/{idp}/sls` with HTTP-Redirect, or `PUT`, posted again from the application's
/// own page with the session cookie: a logout request from the identity provider, or its answer
/// to the application's. A logout request that names the user logged in here dispatches
/// [`SamlLogout`].
///
/// # Errors
///
/// Answers `404` for an unknown identity provider.
pub async fn sls(
    Params(idp): Params<String>,
    parts: Parts,
    session: Session,
    request: Request,
) -> laravel::Result<Response> {
    let saml = Saml::current()?;
    let idp = saml.idp(&idp)?;
    let now = crate::time::now();

    if let Some(fake) = saml.fake() {
        fake.record_logout(idp.name());
        let stored = state::stored_login(&session).filter(|login| login.idp == idp.name());
        session.forget(state::LOGIN);
        SamlLogout {
            idp: idp.name().to_owned(),
            name_id: stored.as_ref().map(|login| login.name_id.value.clone()),
            session_indexes: stored
                .and_then(|login| login.session_index)
                .into_iter()
                .collect(),
            origin: LogoutOrigin::IdentityProvider,
            request: RequestHandle::new(parts),
        }
        .dispatch()
        .await?;
        return Ok(no_store(
            Redirect::to(saml.config().logout_route.clone()).into_response(),
        ));
    }

    let posted =
        (*request.method() == Method::PUT).then(|| request.content().cloned().unwrap_or_default());
    let query = request.uri().query().unwrap_or_default().to_owned();
    let expected = state::take_logout(&session, idp.name(), now);

    // Decoding, parsing and checking take CPU time: off the async workers, a few at a time.
    let checking = idp.clone();
    let permit = saml.check_permit().await?;
    let read = laravel::task::spawn_blocking(move || {
        let _permit = permit;
        let limit = checking.inner().limits.bytes;
        let received = match posted {
            Some(body) => {
                binding::read_post(std::str::from_utf8(&body).unwrap_or_default(), limit)?
            }
            None => binding::read_redirect(&query, checking.config().security.allow_sha1, limit)?,
        };
        match received.kind {
            Kind::Response => {
                messages::read_logout_response(&received, &checking, expected.as_deref())
                    .map(|response| Logout::Response(response, received.relay_state))
            }
            Kind::Request => messages::read_logout_request(&received, &checking, now)
                .map(|request| Logout::Request(request, received.relay_state)),
        }
    })
    .await?;
    let read = match read {
        Ok(read) => read,
        Err(invalid) => return Ok(failed(&saml, idp.name(), &invalid)),
    };

    match read {
        Logout::Response(response, relay_state) => {
            // The user was logged out of the application when the logout started.
            session.forget(state::LOGIN);
            if response.status != STATUS_SUCCESS {
                return Ok(failed(
                    &saml,
                    idp.name(),
                    &Invalid::new(
                        "logout_not_success",
                        format!(
                            "the identity provider answered {}",
                            crate::error::quoted(&response.status)
                        ),
                    ),
                ));
            }
            let target = relay_state
                .and_then(|url| safe_redirect(&url))
                .unwrap_or_else(|| saml.config().logout_route.clone());
            Ok(no_store(Redirect::to(target).into_response()))
        }
        Logout::Request(logout, relay_state) => {
            // Each logout request is used once.
            let fingerprint = hex(&DigestAlgorithm::Sha256
                .digest(format!("{}\n{}", idp.config().idp.entity_id, logout.id).as_bytes()));
            let ttl = logout.valid_until.saturating_sub(now).max(1);
            if !laravel::cache::add(
                &format!("saml2:logout-request:{fingerprint}"),
                true,
                ttl.seconds(),
            )
            .await?
            {
                return Ok(failed(
                    &saml,
                    idp.name(),
                    &Invalid::new(
                        "replayed",
                        format!(
                            "the logout request `{}` was already used",
                            crate::error::quoted(&logout.id)
                        ),
                    ),
                ));
            }

            // Log out only the user this logout names, if they logged in here.
            let stored = state::stored_login(&session).filter(|login| login.idp == idp.name());
            let names_this_user = stored.as_ref().is_some_and(|login| {
                login.name_id.value == logout.name_id.value
                    && (login.name_id.format.is_none()
                        || logout.name_id.format.is_none()
                        || login.name_id.format == logout.name_id.format)
                    && (logout.session_indexes.is_empty()
                        || login
                            .session_index
                            .as_ref()
                            .is_some_and(|index| logout.session_indexes.contains(index)))
            });
            if names_this_user {
                session.forget(state::LOGIN);
                SamlLogout {
                    idp: idp.name().to_owned(),
                    name_id: Some(logout.name_id.value.clone()),
                    session_indexes: logout.session_indexes.clone(),
                    origin: LogoutOrigin::IdentityProvider,
                    request: RequestHandle::new(parts),
                }
                .dispatch()
                .await?;
            }

            let config = &idp.config().idp;
            let Some(endpoint) = config
                .slo_response_url
                .clone()
                .or_else(|| config.slo_url.clone())
            else {
                return Ok(no_store(
                    Redirect::to(saml.config().logout_route.clone()).into_response(),
                ));
            };
            let (_, xml) = messages::logout_response(&idp, &logout.id, STATUS_SUCCESS, now);
            // An answer to an unsigned request is never signed: the application's key would
            // otherwise sign whatever ID and RelayState anyone sends.
            let sign = idp.config().security.logout_response_signed && logout.signed;
            Ok(send(
                &idp,
                &endpoint,
                config.slo_binding,
                Kind::Response,
                &xml,
                relay_state.as_deref(),
                sign,
                &[],
            )?)
        }
    }
}
