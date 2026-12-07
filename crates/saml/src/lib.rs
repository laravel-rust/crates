#![doc = include_str!("../README.md")]

mod binding;
mod config;
mod crypto;
mod error;
mod events;
mod http;
mod idp;
mod messages;
mod provider;
mod response;
mod state;
mod testing;
mod time;
mod user;
mod xml;

pub use config::{
    AC_PASSWORD_PROTECTED_TRANSPORT, AttributeConsumingService, Binding, Comparison, Contact,
    IdentityProviderConfig, IdpConfig, NAMEID_EMAIL_ADDRESS, NAMEID_ENCRYPTED, NAMEID_ENTITY,
    NAMEID_PERSISTENT, NAMEID_TRANSIENT, NAMEID_UNSPECIFIED, Organization, RequestedAttribute,
    RequestedAuthnContext, RoutesConfig, SamlConfig, SecurityConfig, ServiceProviderConfig,
};
pub use crypto::{DigestAlgorithm, SignatureAlgorithm};
pub use error::{Error, Failure};
pub use events::{LogoutOrigin, SamlLogin, SamlLogout};
pub use http::LoginRequest;
pub use idp::Idp;
pub use provider::SamlServiceProvider;
pub use testing::{SamlFake, fake};
pub use user::{FakeUser, SamlUser};
pub use xml::enc::EncryptionAlgorithm;

/// The route handlers, for registering the routes yourself with `SAML2_USE_ROUTES=false`.
///
/// `login`, `logout`, `acs` and `sls` take `GET` and need the session, so they belong in the
/// `web` group; `acs` and `sls` also take `PUT`, without `PreventRequestForgery`: the identity
/// provider's post, sent again from the application's own page. `metadata`, `acs_post` and
/// `sls_post` go outside the `web` group: the browser posts to the last two from the identity
/// provider's site, without the session cookie or a CSRF token, and they answer with the page.
pub mod handlers {
    pub use crate::http::{acs, acs_post, login, logout, metadata, sls, sls_post};
}

/// The identity provider with this name, ready to talk to.
///
/// ```no_run
/// # fn example() -> Result<(), laravel_saml::Error> {
/// let okta = laravel_saml::idp("okta")?;
/// println!("Give {} the metadata at {}", okta.config().idp.entity_id, okta.sp_entity_id());
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Fails with [`Error::UnknownIdp`] when there is none with this name, with
/// [`Error::Config`] when its settings are wrong, and with [`Error::NotRegistered`] outside an
/// application with [`SamlServiceProvider`].
pub fn idp(name: &str) -> Result<Idp, Error> {
    state::Saml::current()?.idp(name)
}

/// Every identity provider whose settings work, in the order of their names.
///
/// # Errors
///
/// Fails with [`Error::NotRegistered`] outside an application with [`SamlServiceProvider`].
pub fn idps() -> Result<Vec<Idp>, Error> {
    Ok(state::Saml::current()?.idps())
}

/// Why the last login or logout failed, flashed into the session by the routes before they
/// redirect to `SAML2_ERROR_ROUTE`: the PHP package's `saml2_error` and `saml2_error_detail`.
#[must_use]
pub fn failure(session: &laravel::session::Session) -> Option<Failure> {
    session.get(state::FAILURE)
}

/// Helpers for this crate's own tests: sign and encrypt as an identity provider would. Not part
/// of the API: they exist only with the `__test-helpers` feature, which the crate's own tests
/// turn on.
#[cfg(feature = "__test-helpers")]
#[doc(hidden)]
#[allow(missing_docs, clippy::missing_errors_doc, clippy::missing_panics_doc)]
pub mod __private {
    use crate::crypto::{Certificate, PrivateKey};

    /// Sign the element with this `ID`, with an enveloped signature after its `Issuer`.
    pub fn sign(
        xml: &str,
        id: &str,
        key_pem: &str,
        certificate_pem: Option<&str>,
        algorithm: crate::SignatureAlgorithm,
        digest: crate::DigestAlgorithm,
    ) -> Result<String, String> {
        let key = PrivateKey::parse(key_pem)?;
        let certificate = certificate_pem
            .map(|pem| Certificate::parse_all(pem).map(|mut all| all.remove(0)))
            .transpose()?;
        crate::xml::dsig::sign(xml, id, &key, certificate.as_ref(), algorithm, digest)
    }

    /// Encrypt an element for the holder of the certificate: an `xenc:EncryptedData`.
    pub fn encrypt(
        xml: &str,
        certificate_pem: &str,
        algorithm: crate::EncryptionAlgorithm,
    ) -> Result<String, String> {
        let certificate = Certificate::parse_all(certificate_pem)?.remove(0);
        crate::xml::enc::encrypt(xml, &certificate, algorithm)
    }

    /// Read the message of an HTTP-Redirect URL: its XML and its RelayState.
    pub fn read_redirect(url: &str) -> Result<(String, Option<String>), String> {
        let query = url.split_once('?').map_or("", |(_, query)| query);
        let received = crate::binding::read_redirect(query, true, crate::xml::Limits::LOCAL.bytes)
            .map_err(|invalid| invalid.reason)?;
        Ok((received.xml, received.relay_state))
    }

    /// The URL of an HTTP-Redirect message, signed with the key when one is given.
    pub fn redirect_url(
        endpoint: &str,
        response: bool,
        xml: &str,
        relay_state: Option<&str>,
        key_pem: Option<&str>,
        algorithm: crate::SignatureAlgorithm,
    ) -> Result<String, String> {
        let key = key_pem.map(PrivateKey::parse).transpose()?;
        let kind = if response {
            crate::binding::Kind::Response
        } else {
            crate::binding::Kind::Request
        };
        crate::binding::redirect_url(
            endpoint,
            kind,
            xml,
            relay_state,
            key.as_ref().map(|key| (key, algorithm)),
            &[],
        )
    }

    /// A SAML time.
    #[must_use]
    pub fn time(seconds: i64) -> String {
        crate::time::format(seconds)
    }

    /// Base64, as the HTTP-POST binding carries messages.
    #[must_use]
    pub fn base64(bytes: &[u8]) -> String {
        crate::crypto::base64_encode(bytes)
    }

    /// Canonicalize a whole document, for comparing with other implementations.
    pub fn canonicalize(xml: &str, exclusive: bool, comments: bool) -> Result<String, String> {
        let document = crate::xml::parse_with(xml, crate::xml::Limits::LOCAL)
            .map_err(|invalid| invalid.reason)?;
        let method = crate::xml::c14n::Method {
            exclusive,
            comments,
            inclusive_prefixes: Vec::new(),
        };
        String::from_utf8(crate::xml::c14n::canonicalize(
            document.root(),
            None,
            &method,
        ))
        .map_err(|error| error.to_string())
    }

    /// Canonicalize the element with this `ID`, with an `InclusiveNamespaces` prefix list for
    /// the exclusive method.
    pub fn canonicalize_id(
        xml: &str,
        id: &str,
        exclusive: bool,
        comments: bool,
        prefixes: &str,
    ) -> Result<String, String> {
        let document = crate::xml::parse_with(xml, crate::xml::Limits::LOCAL)
            .map_err(|invalid| invalid.reason)?;
        let node = document
            .descendants()
            .find(|node| node.attribute("ID") == Some(id))
            .ok_or("no element has this ID")?;
        let method = crate::xml::c14n::Method {
            exclusive,
            comments,
            inclusive_prefixes: Vec::new(),
        }
        .with_prefix_list(prefixes);
        String::from_utf8(crate::xml::c14n::canonicalize(node, None, &method))
            .map_err(|error| error.to_string())
    }

    /// Parse a message as messages from identity providers are, with the default limits, and
    /// count its nodes.
    pub fn parse(xml: &str) -> Result<usize, String> {
        crate::xml::parse(xml)
            .map(|document| document.descendants().count())
            .map_err(|invalid| invalid.reason)
    }
}

/// Validation without an application, for this crate's hostile test suite. Not part of the
/// API: it exists only with the `__test-helpers` feature.
#[cfg(feature = "__test-helpers")]
#[doc(hidden)]
#[allow(missing_docs, clippy::missing_errors_doc, clippy::missing_panics_doc)]
pub mod __check {
    use std::collections::BTreeMap;

    use crate::IdpConfig;
    use crate::idp::Idp;

    /// What a response that passed every check said.
    #[derive(Debug, Clone)]
    pub struct Accepted {
        pub name_id: String,
        pub attributes: BTreeMap<String, Vec<String>>,
        pub friendly_attributes: BTreeMap<String, Vec<String>>,
        pub in_response_to: Option<String>,
        pub response_id: Option<String>,
        pub assertion_id: String,
        pub session_index: Option<String>,
    }

    fn idp(name: &str, config: &IdpConfig, app_url: &str) -> Idp {
        Idp::prepare(
            name,
            config,
            app_url,
            "/saml2",
            std::path::Path::new("."),
            crate::xml::Limits::MESSAGES,
        )
        .unwrap_or_else(|error| panic!("the test settings are wrong: {error}"))
    }

    /// Check a response as the `acs` route does (without the replay cache), at `now`.
    pub fn response(
        name: &str,
        config: &IdpConfig,
        app_url: &str,
        xml: &str,
        request_ids: &[&str],
        now: i64,
    ) -> Result<Accepted, (&'static str, String)> {
        let idp = idp(name, config, app_url);
        let request_ids: Vec<String> = request_ids.iter().map(|id| (*id).to_owned()).collect();
        let validated = crate::response::validate(
            xml,
            &crate::response::Expected {
                idp: &idp,
                request_ids: &request_ids,
                now,
            },
        )
        .map_err(|invalid| (invalid.code, invalid.reason))?;
        let (attributes, friendly_attributes) =
            crate::response::attribute_maps(&validated.attributes);
        Ok(Accepted {
            name_id: validated
                .name_id
                .map(|name_id| name_id.value)
                .unwrap_or_default(),
            attributes,
            friendly_attributes,
            in_response_to: validated.in_response_to,
            response_id: validated.response_id,
            assertion_id: validated.assertion_id,
            session_index: validated.session_index,
        })
    }

    /// Check a logout request from an HTTP-Redirect query string, or posted XML. Returns its
    /// NameID, session indexes, and whether it was signed.
    pub fn logout_request(
        name: &str,
        config: &IdpConfig,
        app_url: &str,
        query: Option<&str>,
        posted: Option<&str>,
        now: i64,
    ) -> Result<(String, Vec<String>), (&'static str, String)> {
        logout_request_signed(name, config, app_url, query, posted, now)
            .map(|(name_id, indexes, _)| (name_id, indexes))
    }

    /// [`logout_request`], with whether a verified signature covered it.
    pub fn logout_request_signed(
        name: &str,
        config: &IdpConfig,
        app_url: &str,
        query: Option<&str>,
        posted: Option<&str>,
        now: i64,
    ) -> Result<(String, Vec<String>, bool), (&'static str, String)> {
        let idp = idp(name, config, app_url);
        let received = received(query, posted, config.security.allow_sha1)?;
        crate::messages::read_logout_request(&received, &idp, now)
            .map(|request| {
                (
                    request.name_id.value,
                    request.session_indexes,
                    request.signed,
                )
            })
            .map_err(|invalid| (invalid.code, invalid.reason))
    }

    /// Check a logout response that should answer `expected`.
    pub fn logout_response(
        name: &str,
        config: &IdpConfig,
        app_url: &str,
        query: Option<&str>,
        posted: Option<&str>,
        expected: Option<&str>,
    ) -> Result<String, (&'static str, String)> {
        let idp = idp(name, config, app_url);
        let received = received(query, posted, config.security.allow_sha1)?;
        crate::messages::read_logout_response(&received, &idp, expected)
            .map(|response| response.status)
            .map_err(|invalid| (invalid.code, invalid.reason))
    }

    fn received(
        query: Option<&str>,
        posted: Option<&str>,
        allow_sha1: bool,
    ) -> Result<crate::binding::Received, (&'static str, String)> {
        let limit = crate::xml::Limits::MESSAGES.bytes;
        let received = match (query, posted) {
            (Some(query), _) => crate::binding::read_redirect(query, allow_sha1, limit),
            (None, Some(xml)) => crate::binding::read_post(
                &format!(
                    "SAMLRequest={}",
                    crate::binding::encode(&crate::crypto::base64_encode(xml.as_bytes()))
                ),
                limit,
            )
            .map(|mut received| {
                if xml.contains(":LogoutResponse") {
                    received.kind = crate::binding::Kind::Response;
                }
                received
            }),
            (None, None) => panic!("give a query string or posted XML"),
        };
        received.map_err(|invalid| (invalid.code, invalid.reason))
    }

    /// A SAML time as Unix seconds.
    #[must_use]
    pub fn time(text: &str) -> i64 {
        crate::time::parse(text).expect("a SAML time")
    }
}
