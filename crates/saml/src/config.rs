//! The configuration, read from the environment.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use laravel::config::Env;
use laravel::http::MiddlewareGroup;

use crate::crypto::{DigestAlgorithm, SignatureAlgorithm};
use crate::xml::enc::EncryptionAlgorithm;

/// `urn:oasis:names:tc:SAML:2.0:nameid-format:persistent`, the NameID format asked for by
/// default.
pub const NAMEID_PERSISTENT: &str = "urn:oasis:names:tc:SAML:2.0:nameid-format:persistent";
/// `urn:oasis:names:tc:SAML:2.0:nameid-format:transient`.
pub const NAMEID_TRANSIENT: &str = "urn:oasis:names:tc:SAML:2.0:nameid-format:transient";
/// `urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress`.
pub const NAMEID_EMAIL_ADDRESS: &str = "urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress";
/// `urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified`.
pub const NAMEID_UNSPECIFIED: &str = "urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified";
/// `urn:oasis:names:tc:SAML:2.0:nameid-format:entity`.
pub const NAMEID_ENTITY: &str = "urn:oasis:names:tc:SAML:2.0:nameid-format:entity";
/// `urn:oasis:names:tc:SAML:2.0:nameid-format:encrypted`.
pub const NAMEID_ENCRYPTED: &str = "urn:oasis:names:tc:SAML:2.0:nameid-format:encrypted";
/// `urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport`, the authentication
/// context asked for by default.
pub const AC_PASSWORD_PROTECTED_TRANSPORT: &str =
    "urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport";

/// The SAML settings: the identity providers and the routes.
///
/// [`SamlServiceProvider`](crate::SamlServiceProvider) reads it from the environment. Change
/// it in your application's `with_config` callback, which runs after the provider:
///
/// ```
/// use laravel_saml::{IdpConfig, SamlConfig};
///
/// let mut config = SamlConfig::default();
/// let mut okta = IdpConfig::default();
/// okta.idp.entity_id = "http://www.okta.com/exk1abcd".to_owned();
/// okta.idp.sso_url = "https://example.okta.com/app/example/exk1abcd/sso/saml".to_owned();
/// okta.security.want_assertions_signed = true;
/// config.idps.insert("okta".to_owned(), okta);
/// config.login_route = "/dashboard".to_owned();
/// ```
#[derive(Clone)]
#[non_exhaustive]
pub struct SamlConfig {
    /// The identity providers, by name: `SAML2_IDPS`. Each reads `SAML2_<NAME>_*`.
    pub idps: BTreeMap<String, IdpConfig>,
    /// The routes this crate adds.
    pub routes: RoutesConfig,
    /// Where users go after logging in, when they didn't ask for a page: `SAML2_LOGIN_ROUTE`.
    pub login_route: String,
    /// Where users go after logging out, when they didn't ask for a page:
    /// `SAML2_LOGOUT_ROUTE`.
    pub logout_route: String,
    /// Where users go when a login or logout fails: `SAML2_ERROR_ROUTE`.
    pub error_route: String,
    /// Whether [`SamlUser::raw_response`](crate::SamlUser::raw_response) holds the response's
    /// XML: `SAML2_RAW_ASSERTION`.
    pub raw_assertion: bool,
    /// How long a login or logout request waits for the identity provider's answer:
    /// `SAML2_REQUEST_LIFETIME`, in seconds.
    pub request_lifetime: Duration,
    /// The largest message accepted from an identity provider, in bytes of XML once decoded
    /// (and decrypted): `SAML2_MAX_MESSAGE_SIZE`, 512 KiB by default.
    pub max_message_size: usize,
    /// The most XML nodes (elements, text, comments) a message may have:
    /// `SAML2_MAX_MESSAGE_NODES`, 20,000 by default.
    pub max_message_nodes: u32,
    /// How many messages from identity providers are checked at once; the others wait their
    /// turn: `SAML2_MAX_CONCURRENT_CHECKS`, the number of CPUs by default.
    pub max_concurrent_checks: usize,
}

impl Default for SamlConfig {
    fn default() -> Self {
        Self {
            idps: BTreeMap::new(),
            routes: RoutesConfig::default(),
            login_route: "/".to_owned(),
            logout_route: "/".to_owned(),
            error_route: "/".to_owned(),
            raw_assertion: false,
            request_lifetime: Duration::from_secs(3600),
            max_message_size: crate::xml::Limits::MESSAGES.bytes,
            max_message_nodes: crate::xml::Limits::MESSAGES.nodes,
            max_concurrent_checks: std::thread::available_parallelism()
                .map_or(2, std::num::NonZero::get),
        }
    }
}

impl fmt::Debug for SamlConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SamlConfig")
            .field("idps", &self.idps)
            .field("routes", &self.routes)
            .field("login_route", &self.login_route)
            .field("logout_route", &self.logout_route)
            .field("error_route", &self.error_route)
            .field("raw_assertion", &self.raw_assertion)
            .field("request_lifetime", &self.request_lifetime)
            .field("max_message_size", &self.max_message_size)
            .field("max_message_nodes", &self.max_message_nodes)
            .field("max_concurrent_checks", &self.max_concurrent_checks)
            .finish()
    }
}

impl SamlConfig {
    /// Read the configuration from the `SAML2_*` variables.
    #[must_use]
    pub fn from_env(env: &Env) -> Self {
        let defaults = Self::default();
        let idps = list(env, "SAML2_IDPS")
            .into_iter()
            .map(|name| {
                let config = IdpConfig::from_env(env, &name);
                (name, config)
            })
            .collect();

        Self {
            idps,
            routes: RoutesConfig {
                enabled: env.get("SAML2_USE_ROUTES").unwrap_or(true),
                prefix: env
                    .get::<String>("SAML2_ROUTES_PREFIX")
                    .unwrap_or(defaults.routes.prefix),
                middleware: MiddlewareGroup::new(),
                throttle: env
                    .get("SAML2_ROUTES_THROTTLE")
                    .unwrap_or(defaults.routes.throttle),
            },
            login_route: env.get("SAML2_LOGIN_ROUTE").unwrap_or(defaults.login_route),
            logout_route: env
                .get("SAML2_LOGOUT_ROUTE")
                .unwrap_or(defaults.logout_route),
            error_route: env.get("SAML2_ERROR_ROUTE").unwrap_or(defaults.error_route),
            raw_assertion: env.get("SAML2_RAW_ASSERTION").unwrap_or(false),
            request_lifetime: env
                .get::<u64>("SAML2_REQUEST_LIFETIME")
                .map_or(defaults.request_lifetime, Duration::from_secs),
            max_message_size: env
                .get("SAML2_MAX_MESSAGE_SIZE")
                .unwrap_or(defaults.max_message_size),
            max_message_nodes: env
                .get("SAML2_MAX_MESSAGE_NODES")
                .unwrap_or(defaults.max_message_nodes),
            max_concurrent_checks: env
                .get("SAML2_MAX_CONCURRENT_CHECKS")
                .unwrap_or(defaults.max_concurrent_checks),
        }
    }

    /// The limits messages from identity providers are parsed with.
    pub(crate) fn limits(&self) -> crate::xml::Limits {
        crate::xml::Limits::messages(self.max_message_size, self.max_message_nodes)
    }

    /// The identity provider with this name.
    #[must_use]
    pub fn idp(&self, name: &str) -> Option<&IdpConfig> {
        self.idps.get(name)
    }
}

/// The routes: `/{prefix}/{idp}/metadata`, `login`, `logout`, `acs` and `sls`.
#[derive(Clone)]
#[non_exhaustive]
pub struct RoutesConfig {
    /// Whether the routes are added: `SAML2_USE_ROUTES`.
    pub enabled: bool,
    /// The path the routes live under: `SAML2_ROUTES_PREFIX`, `/saml2` by default. An empty
    /// prefix puts them at `/{idp}/...`.
    pub prefix: String,
    /// More middleware for the routes, set in `with_config`.
    pub middleware: MiddlewareGroup,
    /// How many requests a minute each client (an IPv4 address, an IPv6 `/64` network, or a
    /// logged-in user) may make to each kind of route, counted apart: `metadata`; `login` and
    /// `logout`; the two `acs` routes; the two `sls` routes. `SAML2_ROUTES_THROTTLE`, 600 by
    /// default. A login counts once against `login` and twice against `acs`, so everyone behind
    /// one address shares 300 logins a minute. `0` turns the limits off, for when your own
    /// middleware limits the routes.
    pub throttle: u32,
}

impl Default for RoutesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            prefix: "/saml2".to_owned(),
            middleware: MiddlewareGroup::new(),
            throttle: 600,
        }
    }
}

impl fmt::Debug for RoutesConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RoutesConfig")
            .field("enabled", &self.enabled)
            .field("prefix", &self.prefix)
            .field("middleware", &self.middleware.names().collect::<Vec<_>>())
            .field("throttle", &self.throttle)
            .finish()
    }
}

impl RoutesConfig {
    /// The prefix with one leading slash and no trailing slash, `""` for none.
    pub(crate) fn normalized_prefix(&self) -> String {
        let trimmed = self.prefix.trim().trim_matches('/');
        if trimmed.is_empty() {
            String::new()
        } else {
            format!("/{trimmed}")
        }
    }
}

/// A SAML binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Binding {
    /// `urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect`: the message rides in the query
    /// string, deflated, and its signature too.
    #[default]
    HttpRedirect,
    /// `urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST`: the browser posts a form that holds
    /// the message, with its signature inside the XML.
    HttpPost,
}

impl Binding {
    /// The binding's URI.
    #[must_use]
    pub const fn uri(self) -> &'static str {
        match self {
            Self::HttpRedirect => "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect",
            Self::HttpPost => "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST",
        }
    }

    /// The binding with this URI.
    #[must_use]
    pub fn from_uri(uri: &str) -> Option<Self> {
        [Self::HttpRedirect, Self::HttpPost]
            .into_iter()
            .find(|binding| binding.uri() == uri)
    }
}

impl FromStr for Binding {
    type Err = String;

    /// Reads the URI, or `redirect` / `post`.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        Self::from_uri(value)
            .or_else(|| match value.to_ascii_lowercase().as_str() {
                "redirect" | "http-redirect" => Some(Self::HttpRedirect),
                "post" | "http-post" => Some(Self::HttpPost),
                _ => None,
            })
            .ok_or_else(|| format!("`{value}` isn't a SAML binding; use redirect or post"))
    }
}

/// One identity provider, and how this application talks to it.
///
/// It holds the settings of a PHP `{idpName}_idp_settings.php` file: the service provider's
/// side (`sp`), the identity provider's (`idp`), the `security` block, and the contacts and
/// organization published in the metadata.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct IdpConfig {
    /// This application, as the identity provider sees it.
    pub sp: ServiceProviderConfig,
    /// The identity provider.
    pub idp: IdentityProviderConfig,
    /// What is signed, encrypted and required.
    pub security: SecurityConfig,
    /// The contacts published in the metadata: `SAML2_<NAME>_CONTACT_TECHNICAL_NAME` and
    /// `..._EMAIL`, `SAML2_<NAME>_CONTACT_SUPPORT_NAME` and `..._EMAIL`.
    pub contacts: Vec<Contact>,
    /// The organization published in the metadata: `SAML2_<NAME>_ORGANIZATION_NAME`,
    /// `..._DISPLAYNAME` and `..._URL`.
    pub organization: Option<Organization>,
}

impl IdpConfig {
    /// Read the identity provider `name` from the `SAML2_<NAME>_*` variables, where `<NAME>`
    /// is the name in upper case with `-` and `.` replaced by `_`.
    ///
    /// When `SAML2_<NAME>_IDP_METADATA` names an IdP metadata file, the identity provider's
    /// entity ID, URLs, bindings and certificates come from it; the `SAML2_<NAME>_IDP_*`
    /// variables that are set win over it.
    #[must_use]
    pub fn from_env(env: &Env, name: &str) -> Self {
        let prefix = env_prefix(name);
        let get = |key: &str| env.get::<String>(&format!("{prefix}{key}"));
        let flag = |key: &str, default: bool| {
            env.get::<bool>(&format!("{prefix}{key}"))
                .unwrap_or(default)
        };

        let defaults = SecurityConfig::default();
        let security = SecurityConfig {
            name_id_encrypted: flag("NAMEID_ENCRYPTED", defaults.name_id_encrypted),
            authn_requests_signed: flag("AUTHN_REQUESTS_SIGNED", defaults.authn_requests_signed),
            logout_request_signed: flag("LOGOUT_REQUEST_SIGNED", defaults.logout_request_signed),
            logout_response_signed: flag("LOGOUT_RESPONSE_SIGNED", defaults.logout_response_signed),
            sign_metadata: flag("SIGN_METADATA", defaults.sign_metadata),
            want_messages_signed: flag("WANT_MESSAGES_SIGNED", defaults.want_messages_signed),
            want_logout_requests_signed: flag(
                "WANT_LOGOUT_REQUESTS_SIGNED",
                defaults.want_logout_requests_signed,
            ),
            want_assertions_signed: flag("WANT_ASSERTIONS_SIGNED", defaults.want_assertions_signed),
            want_assertions_encrypted: flag(
                "WANT_ASSERTIONS_ENCRYPTED",
                defaults.want_assertions_encrypted,
            ),
            want_name_id: flag("WANT_NAMEID", defaults.want_name_id),
            want_name_id_encrypted: flag("WANT_NAMEID_ENCRYPTED", defaults.want_name_id_encrypted),
            requested_authn_context: get("REQUESTED_AUTHN_CONTEXT")
                .map_or(defaults.requested_authn_context.clone(), |value| {
                    RequestedAuthnContext::parse(&value)
                }),
            requested_authn_context_comparison: env
                .get(&format!("{prefix}REQUESTED_AUTHN_CONTEXT_COMPARISON"))
                .unwrap_or(defaults.requested_authn_context_comparison),
            signature_algorithm: env
                .get(&format!("{prefix}SIGNATURE_ALGORITHM"))
                .unwrap_or(defaults.signature_algorithm),
            digest_algorithm: env
                .get(&format!("{prefix}DIGEST_ALGORITHM"))
                .unwrap_or(defaults.digest_algorithm),
            encryption_algorithm: env
                .get(&format!("{prefix}ENCRYPTION_ALGORITHM"))
                .unwrap_or(defaults.encryption_algorithm),
            reject_unsolicited_responses: flag(
                "REJECT_UNSOLICITED_RESPONSES",
                defaults.reject_unsolicited_responses,
            ),
            allowed_clock_skew: env
                .get::<u64>(&format!("{prefix}ALLOWED_CLOCK_SKEW"))
                .map_or(defaults.allowed_clock_skew, Duration::from_secs),
            allow_sha1: flag("ALLOW_SHA1", defaults.allow_sha1),
            allow_cbc: flag("ALLOW_CBC_ENCRYPTION", defaults.allow_cbc),
            allow_repeat_attribute_name: flag(
                "ALLOW_REPEAT_ATTRIBUTE_NAME",
                defaults.allow_repeat_attribute_name,
            ),
        };

        let sp = ServiceProviderConfig {
            entity_id: get("SP_ENTITYID"),
            acs_url: get("SP_ACS_URL"),
            sls_url: get("SP_SLS_URL"),
            sls_binding: env
                .get(&format!("{prefix}SP_SLS_BINDING"))
                .unwrap_or_default(),
            name_id_format: get("SP_NAMEID_FORMAT").unwrap_or_else(|| NAMEID_PERSISTENT.to_owned()),
            x509_cert: get("SP_X509"),
            x509_cert_new: get("SP_X509_NEW"),
            private_key: get("SP_PRIVATEKEY"),
            attribute_consuming_service: None,
        };

        let mut idp = IdentityProviderConfig {
            metadata: get("IDP_METADATA"),
            ..IdentityProviderConfig::default()
        };
        if let Some(value) = get("IDP_ENTITYID") {
            idp.entity_id = value;
        }
        if let Some(value) = get("IDP_SSO_URL") {
            idp.sso_url = value;
        }
        if let Some(value) = env.get(&format!("{prefix}IDP_SSO_BINDING")) {
            idp.sso_binding = value;
        }
        if let Some(value) = get("IDP_SL_URL") {
            idp.slo_url = Some(value);
        }
        if let Some(value) = get("IDP_SL_RESPONSE_URL") {
            idp.slo_response_url = Some(value);
        }
        if let Some(value) = env.get(&format!("{prefix}IDP_SL_BINDING")) {
            idp.slo_binding = value;
        }
        if let Some(value) = get("IDP_X509") {
            idp.x509_certs = vec![value];
        }
        if let Some(value) = get("IDP_X509_ENCRYPTION") {
            idp.x509_certs_encryption = vec![value];
        }
        if let Some(value) = get("IDP_CERT_FINGERPRINT") {
            idp.cert_fingerprint = Some(value);
        }
        if let Some(value) = env.get(&format!("{prefix}IDP_CERT_FINGERPRINT_ALGORITHM")) {
            idp.cert_fingerprint_algorithm = Some(value);
        }
        idp.metadata_entity_id = get("IDP_METADATA_ENTITYID");

        let mut contacts = Vec::new();
        for kind in ["technical", "support", "administrative", "billing", "other"] {
            let upper = kind.to_ascii_uppercase();
            let name = get(&format!("CONTACT_{upper}_NAME"))
                .or_else(|| env.get(&format!("SAML2_CONTACT_{upper}_NAME")));
            let email = get(&format!("CONTACT_{upper}_EMAIL"))
                .or_else(|| env.get(&format!("SAML2_CONTACT_{upper}_EMAIL")));
            if name.is_some() || email.is_some() {
                contacts.push(Contact {
                    kind: kind.to_owned(),
                    given_name: name.unwrap_or_default(),
                    email: email.unwrap_or_default(),
                });
            }
        }

        let organization_name =
            get("ORGANIZATION_NAME").or_else(|| env.get("SAML2_ORGANIZATION_NAME"));
        let organization = organization_name.map(|name| Organization {
            display_name: get("ORGANIZATION_DISPLAYNAME")
                .or_else(|| env.get("SAML2_ORGANIZATION_DISPLAYNAME"))
                .unwrap_or_else(|| name.clone()),
            url: get("ORGANIZATION_URL")
                .or_else(|| env.get("SAML2_ORGANIZATION_URL"))
                .unwrap_or_default(),
            lang: get("ORGANIZATION_LANG")
                .or_else(|| env.get("SAML2_ORGANIZATION_LANG"))
                .unwrap_or_else(|| "en-US".to_owned()),
            name,
        });

        Self {
            sp,
            idp,
            security,
            contacts,
            organization,
        }
    }
}

/// The prefix of an identity provider's variables: `SAML2_<NAME>_`.
pub(crate) fn env_prefix(name: &str) -> String {
    let upper: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("SAML2_{upper}_")
}

/// This application as a SAML service provider. Its `Debug` output leaves the private key out.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ServiceProviderConfig {
    /// The application's entity ID: `SAML2_<NAME>_SP_ENTITYID`. Without it, the URL of the
    /// metadata route, as the PHP package does.
    pub entity_id: Option<String>,
    /// Where the identity provider posts responses: `SAML2_<NAME>_SP_ACS_URL`. Without it,
    /// the URL of the `acs` route.
    pub acs_url: Option<String>,
    /// Where the identity provider sends logout messages: `SAML2_<NAME>_SP_SLS_URL`. Without
    /// it, the URL of the `sls` route.
    pub sls_url: Option<String>,
    /// The binding asked for at `sls_url`, published in the metadata:
    /// `SAML2_<NAME>_SP_SLS_BINDING`, `redirect` by default. The route takes both.
    pub sls_binding: Binding,
    /// The NameID format asked for: `SAML2_<NAME>_SP_NAMEID_FORMAT`, persistent by default.
    pub name_id_format: String,
    /// The application's certificate, published in the metadata: `SAML2_<NAME>_SP_X509`.
    /// PEM, a base64 body, or `file://path`.
    pub x509_cert: Option<String>,
    /// The next certificate during a key rollover, published in the metadata next to the
    /// current one: `SAML2_<NAME>_SP_X509_NEW`.
    pub x509_cert_new: Option<String>,
    /// The application's private key, which signs requests and decrypts assertions:
    /// `SAML2_<NAME>_SP_PRIVATEKEY`. PEM, a base64 body, or `file://path`.
    pub private_key: Option<String>,
    /// The attributes the application asks for, published in the metadata. Set it in
    /// `with_config`.
    pub attribute_consuming_service: Option<AttributeConsumingService>,
}

impl fmt::Debug for ServiceProviderConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ServiceProviderConfig")
            .field("entity_id", &self.entity_id)
            .field("acs_url", &self.acs_url)
            .field("sls_url", &self.sls_url)
            .field("sls_binding", &self.sls_binding)
            .field("name_id_format", &self.name_id_format)
            .field("x509_cert", &self.x509_cert)
            .field("x509_cert_new", &self.x509_cert_new)
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "attribute_consuming_service",
                &self.attribute_consuming_service,
            )
            .finish()
    }
}

/// The identity provider's endpoints and keys.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct IdentityProviderConfig {
    /// The identity provider's entity ID: `SAML2_<NAME>_IDP_ENTITYID`.
    pub entity_id: String,
    /// Its single sign-on URL: `SAML2_<NAME>_IDP_SSO_URL`.
    pub sso_url: String,
    /// The binding of `sso_url`: `SAML2_<NAME>_IDP_SSO_BINDING`, `redirect` by default.
    pub sso_binding: Binding,
    /// Its single logout URL: `SAML2_<NAME>_IDP_SL_URL`. Without it, logging out only logs out
    /// of the application.
    pub slo_url: Option<String>,
    /// Where logout responses go, when not to `slo_url`: `SAML2_<NAME>_IDP_SL_RESPONSE_URL`.
    pub slo_response_url: Option<String>,
    /// The binding of the logout URLs: `SAML2_<NAME>_IDP_SL_BINDING`, `redirect` by default.
    pub slo_binding: Binding,
    /// The certificates its signatures are checked with: `SAML2_<NAME>_IDP_X509`, which may
    /// hold several PEM blocks during a rollover.
    pub x509_certs: Vec<String>,
    /// The certificates to encrypt NameIDs for it with: `SAML2_<NAME>_IDP_X509_ENCRYPTION`.
    /// Without them, the first signing certificate.
    pub x509_certs_encryption: Vec<String>,
    /// Instead of the certificates, the fingerprint of the certificate it signs with, matched
    /// against the certificate its signatures carry: `SAML2_<NAME>_IDP_CERT_FINGERPRINT`.
    pub cert_fingerprint: Option<String>,
    /// The fingerprint's digest: `SAML2_<NAME>_IDP_CERT_FINGERPRINT_ALGORITHM`. Without it,
    /// told from the fingerprint's length.
    pub cert_fingerprint_algorithm: Option<DigestAlgorithm>,
    /// An IdP metadata file to read the rest from: `SAML2_<NAME>_IDP_METADATA`.
    pub metadata: Option<String>,
    /// Which entity of the metadata file to read, when it has several:
    /// `SAML2_<NAME>_IDP_METADATA_ENTITYID`.
    pub metadata_entity_id: Option<String>,
}

/// The authentication context asked for in login requests.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RequestedAuthnContext {
    /// No `RequestedAuthnContext`: `SAML2_<NAME>_REQUESTED_AUTHN_CONTEXT=false`.
    None,
    /// These classes: `true` asks for `PasswordProtectedTransport`, the default, and a
    /// comma-separated list asks for the classes listed.
    Classes(Vec<String>),
}

impl RequestedAuthnContext {
    fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "false" | "0" | "no" | "off" | "" => Self::None,
            "true" | "1" | "yes" | "on" => {
                Self::Classes(vec![AC_PASSWORD_PROTECTED_TRANSPORT.to_owned()])
            }
            _ => Self::Classes(
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|class| !class.is_empty())
                    .map(str::to_owned)
                    .collect(),
            ),
        }
    }
}

/// How the identity provider compares the requested authentication context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Comparison {
    /// `exact`, the default.
    #[default]
    Exact,
    /// `minimum`.
    Minimum,
    /// `maximum`.
    Maximum,
    /// `better`.
    Better,
}

impl Comparison {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Minimum => "minimum",
            Self::Maximum => "maximum",
            Self::Better => "better",
        }
    }
}

impl FromStr for Comparison {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "exact" => Ok(Self::Exact),
            "minimum" => Ok(Self::Minimum),
            "maximum" => Ok(Self::Maximum),
            "better" => Ok(Self::Better),
            other => Err(format!("`{other}` isn't exact, minimum, maximum or better")),
        }
    }
}

/// What is signed, encrypted and required: the PHP settings' `security` block.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SecurityConfig {
    /// Encrypt the NameID of the logout requests sent: `SAML2_<NAME>_NAMEID_ENCRYPTED`.
    pub name_id_encrypted: bool,
    /// Sign login requests: `SAML2_<NAME>_AUTHN_REQUESTS_SIGNED`.
    pub authn_requests_signed: bool,
    /// Sign logout requests: `SAML2_<NAME>_LOGOUT_REQUEST_SIGNED`.
    pub logout_request_signed: bool,
    /// Sign logout responses: `SAML2_<NAME>_LOGOUT_RESPONSE_SIGNED`.
    pub logout_response_signed: bool,
    /// Sign the metadata: `SAML2_<NAME>_SIGN_METADATA`.
    pub sign_metadata: bool,
    /// Require responses and logout responses to be signed as a whole:
    /// `SAML2_<NAME>_WANT_MESSAGES_SIGNED`.
    pub want_messages_signed: bool,
    /// Require logout requests to be signed (in the query string with HTTP-Redirect, in the
    /// XML with HTTP-POST), as SAML's profiles say they must be:
    /// `SAML2_<NAME>_WANT_LOGOUT_REQUESTS_SIGNED`, on by default.
    pub want_logout_requests_signed: bool,
    /// Require assertions to be signed themselves: `SAML2_<NAME>_WANT_ASSERTIONS_SIGNED`.
    pub want_assertions_signed: bool,
    /// Require assertions to be encrypted: `SAML2_<NAME>_WANT_ASSERTIONS_ENCRYPTED`.
    pub want_assertions_encrypted: bool,
    /// Require a NameID: `SAML2_<NAME>_WANT_NAMEID`, on by default.
    pub want_name_id: bool,
    /// Require the NameID to be encrypted: `SAML2_<NAME>_WANT_NAMEID_ENCRYPTED`.
    pub want_name_id_encrypted: bool,
    /// The authentication context asked for: `SAML2_<NAME>_REQUESTED_AUTHN_CONTEXT`.
    pub requested_authn_context: RequestedAuthnContext,
    /// How it is compared: `SAML2_<NAME>_REQUESTED_AUTHN_CONTEXT_COMPARISON`.
    pub requested_authn_context_comparison: Comparison,
    /// The algorithm of the signatures made: `SAML2_<NAME>_SIGNATURE_ALGORITHM`, rsa-sha256.
    pub signature_algorithm: SignatureAlgorithm,
    /// Their digest: `SAML2_<NAME>_DIGEST_ALGORITHM`, sha256.
    pub digest_algorithm: DigestAlgorithm,
    /// How NameIDs are encrypted for the identity provider:
    /// `SAML2_<NAME>_ENCRYPTION_ALGORITHM`, aes128-gcm.
    pub encryption_algorithm: EncryptionAlgorithm,
    /// Refuse responses that answer no request of this application (identity provider
    /// initiated logins): `SAML2_<NAME>_REJECT_UNSOLICITED_RESPONSES`, on by default.
    pub reject_unsolicited_responses: bool,
    /// The clock difference allowed with the identity provider:
    /// `SAML2_<NAME>_ALLOWED_CLOCK_SKEW`, in seconds, 180 by default.
    pub allowed_clock_skew: Duration,
    /// Accept signatures, digests and fingerprints made with SHA-1:
    /// `SAML2_<NAME>_ALLOW_SHA1`.
    pub allow_sha1: bool,
    /// Accept assertions and NameIDs encrypted with AES-CBC or Triple DES, which don't detect
    /// changes to the ciphertext: `SAML2_<NAME>_ALLOW_CBC_ENCRYPTION`, off by default. Even
    /// when on, they are only decrypted when a verified signature of the whole message covers
    /// them.
    pub allow_cbc: bool,
    /// Accept two attributes with the same name, merging their values:
    /// `SAML2_<NAME>_ALLOW_REPEAT_ATTRIBUTE_NAME`.
    pub allow_repeat_attribute_name: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            name_id_encrypted: false,
            authn_requests_signed: false,
            logout_request_signed: false,
            logout_response_signed: false,
            sign_metadata: false,
            want_messages_signed: false,
            want_logout_requests_signed: true,
            want_assertions_signed: false,
            want_assertions_encrypted: false,
            want_name_id: true,
            want_name_id_encrypted: false,
            requested_authn_context: RequestedAuthnContext::Classes(vec![
                AC_PASSWORD_PROTECTED_TRANSPORT.to_owned(),
            ]),
            requested_authn_context_comparison: Comparison::Exact,
            signature_algorithm: SignatureAlgorithm::RsaSha256,
            digest_algorithm: DigestAlgorithm::Sha256,
            encryption_algorithm: EncryptionAlgorithm::Aes128Gcm,
            reject_unsolicited_responses: true,
            allowed_clock_skew: Duration::from_secs(180),
            allow_sha1: false,
            allow_cbc: false,
            allow_repeat_attribute_name: false,
        }
    }
}

/// A contact published in the metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Contact {
    /// `technical`, `support`, `administrative`, `billing` or `other`.
    pub kind: String,
    /// The contact's name.
    pub given_name: String,
    /// The contact's email address.
    pub email: String,
}

impl Contact {
    /// A contact.
    #[must_use]
    pub fn new(
        kind: impl Into<String>,
        given_name: impl Into<String>,
        email: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.into(),
            given_name: given_name.into(),
            email: email.into(),
        }
    }
}

/// The organization published in the metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Organization {
    /// Its name.
    pub name: String,
    /// The name to show.
    pub display_name: String,
    /// Its website.
    pub url: String,
    /// The language of these, `en-US` by default.
    pub lang: String,
}

impl Organization {
    /// An organization, described in `en-US`.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        display_name: impl Into<String>,
        url: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            display_name: display_name.into(),
            url: url.into(),
            lang: "en-US".to_owned(),
        }
    }
}

/// The attributes the application asks for, published in the metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct AttributeConsumingService {
    /// The service's name.
    pub service_name: String,
    /// What it is.
    pub service_description: Option<String>,
    /// The attributes.
    pub requested_attributes: Vec<RequestedAttribute>,
}

impl AttributeConsumingService {
    /// A service asking for these attributes.
    #[must_use]
    pub fn new(
        service_name: impl Into<String>,
        requested_attributes: Vec<RequestedAttribute>,
    ) -> Self {
        Self {
            service_name: service_name.into(),
            service_description: None,
            requested_attributes,
        }
    }
}

/// An attribute asked for in the metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RequestedAttribute {
    /// The attribute's name.
    pub name: String,
    /// Its name format.
    pub name_format: Option<String>,
    /// Its friendly name.
    pub friendly_name: Option<String>,
    /// Whether the application needs it.
    pub is_required: bool,
    /// The values asked for, if only some are.
    pub values: Vec<String>,
}

impl RequestedAttribute {
    /// An optional attribute.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Mark it required.
    #[must_use]
    pub fn required(mut self) -> Self {
        self.is_required = true;
        self
    }
}

/// A comma-separated list.
fn list(env: &Env, key: &str) -> Vec<String> {
    env.get::<String>(key)
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_leaves_the_private_key_out() {
        let mut config = IdpConfig::default();
        config.sp.private_key =
            Some("-----BEGIN PRIVATE KEY-----\nsecret-key-material\n".to_owned());
        let shown = format!("{config:?}");
        assert!(!shown.contains("secret-key-material"), "{shown}");
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn the_secure_defaults() {
        let security = SecurityConfig::default();
        assert!(!security.allow_cbc);
        assert!(security.want_logout_requests_signed);
        assert!(security.reject_unsolicited_responses);
        let config = SamlConfig::default();
        assert_eq!(
            (config.max_message_size, config.max_message_nodes),
            (512 * 1024, 20_000)
        );
        assert_eq!(config.routes.throttle, 600);
        assert!(config.max_concurrent_checks >= 1);
    }

    #[test]
    fn variable_prefixes_are_upper_case() {
        assert_eq!(env_prefix("okta"), "SAML2_OKTA_");
        assert_eq!(env_prefix("my-idp.2"), "SAML2_MY_IDP_2_");
    }

    #[test]
    fn the_route_prefix_is_normalized() {
        let mut routes = RoutesConfig::default();
        assert_eq!(routes.normalized_prefix(), "/saml2");
        routes.prefix = "sso/".to_owned();
        assert_eq!(routes.normalized_prefix(), "/sso");
        routes.prefix = "/".to_owned();
        assert_eq!(routes.normalized_prefix(), "");
    }

    #[test]
    fn requested_authn_context_reads_flags_and_lists() {
        assert_eq!(
            RequestedAuthnContext::parse("false"),
            RequestedAuthnContext::None
        );
        assert_eq!(
            RequestedAuthnContext::parse("true"),
            RequestedAuthnContext::Classes(vec![AC_PASSWORD_PROTECTED_TRANSPORT.to_owned()])
        );
        assert_eq!(
            RequestedAuthnContext::parse("urn:a, urn:b"),
            RequestedAuthnContext::Classes(vec!["urn:a".to_owned(), "urn:b".to_owned()])
        );
    }

    #[test]
    fn bindings_read_short_names() {
        assert_eq!("post".parse::<Binding>().unwrap(), Binding::HttpPost);
        assert_eq!(
            "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect"
                .parse::<Binding>()
                .unwrap(),
            Binding::HttpRedirect
        );
        assert!("soap".parse::<Binding>().is_err());
    }
}
