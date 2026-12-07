//! An identity provider made ready: its URLs worked out, its keys and certificates parsed.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use roxmltree::Node;

use crate::config::{Binding, IdentityProviderConfig, IdpConfig, NAMEID_UNSPECIFIED};
use crate::crypto::{Certificate, DigestAlgorithm, PrivateKey, parse_fingerprint};
use crate::error::Error;
use crate::xml::{self, NS_DS, NS_MD, children, escape_attribute, escape_text, is};

/// How long the published metadata says it is valid, as php-saml does: two days.
const METADATA_VALID_FOR: i64 = 2 * 24 * 3600;
/// How long the identity provider may cache it: a week.
const METADATA_CACHE_SECONDS: i64 = 7 * 24 * 3600;

/// One identity provider of the application, ready to talk to.
///
/// Get it with [`idp`](crate::idp()). It holds the settings of [`IdpConfig`] with the URLs
/// worked out and the keys read.
#[derive(Clone)]
pub struct Idp(Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) name: String,
    pub(crate) config: IdpConfig,
    pub(crate) sp_entity_id: String,
    pub(crate) acs_url: String,
    pub(crate) sls_url: String,
    pub(crate) signing: Vec<Certificate>,
    pub(crate) fingerprints: Vec<(DigestAlgorithm, Vec<u8>)>,
    pub(crate) encryption: Option<Certificate>,
    pub(crate) sp_cert: Option<Certificate>,
    pub(crate) sp_cert_new: Option<Certificate>,
    pub(crate) sp_key: Option<PrivateKey>,
    /// How large the identity provider's messages may be.
    pub(crate) limits: crate::xml::Limits,
}

impl fmt::Debug for Idp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Idp")
            .field("name", &self.0.name)
            .field("entity_id", &self.0.config.idp.entity_id)
            .field("sp_entity_id", &self.0.sp_entity_id)
            .field("acs_url", &self.0.acs_url)
            .field("sls_url", &self.0.sls_url)
            .finish_non_exhaustive()
    }
}

impl Idp {
    /// The keys and certificates.
    pub(crate) fn inner(&self) -> &Inner {
        &self.0
    }
}

impl Idp {
    /// Make an identity provider ready: read its metadata file and keys, work out the URLs,
    /// and check that the settings go together.
    pub(crate) fn prepare(
        name: &str,
        config: &IdpConfig,
        app_url: &str,
        prefix: &str,
        base_path: &Path,
        limits: crate::xml::Limits,
    ) -> Result<Self, Error> {
        let fail = |message: String| Error::config(name, message);
        let mut config = config.clone();

        if let Some(path) = config.idp.metadata.clone() {
            let text = read_value(&path, base_path).map_err(&fail)?;
            let from_metadata = IdentityProviderConfig::parse_metadata(
                &text,
                config.idp.metadata_entity_id.as_deref(),
                config.idp.sso_binding,
                config.idp.slo_binding,
            )
            .map_err(|message| {
                fail(format!(
                    "the IdP metadata `{path}` can't be used: {message}"
                ))
            })?;
            config.idp = merge(config.idp, from_metadata);
        }

        let base = format!(
            "{}{prefix}/{}",
            app_url.trim_end_matches('/'),
            encode_segment(name)
        );
        let sp_entity_id = config
            .sp
            .entity_id
            .clone()
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| format!("{base}/metadata"));
        let acs_url = config
            .sp
            .acs_url
            .clone()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| format!("{base}/acs"));
        let sls_url = config
            .sp
            .sls_url
            .clone()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| format!("{base}/sls"));

        if config.idp.entity_id.trim().is_empty() {
            return Err(fail(format!(
                "set {}IDP_ENTITYID, or an IdP metadata file",
                crate::config::env_prefix(name)
            )));
        }
        if !is_http_url(&config.idp.sso_url) {
            return Err(fail(format!(
                "the IdP's single sign-on URL `{}` isn't an http(s) URL; set {}IDP_SSO_URL",
                config.idp.sso_url,
                crate::config::env_prefix(name)
            )));
        }
        for url in [&config.idp.slo_url, &config.idp.slo_response_url]
            .into_iter()
            .flatten()
        {
            if !is_http_url(url) {
                return Err(fail(format!(
                    "the IdP's single logout URL `{url}` isn't an http(s) URL"
                )));
            }
        }

        let mut signing = Vec::new();
        for text in &config.idp.x509_certs {
            let text = read_value(text, base_path).map_err(&fail)?;
            signing.extend(
                Certificate::parse_all(&text)
                    .map_err(|message| fail(format!("the IdP certificate: {message}")))?,
            );
        }
        let mut fingerprints = Vec::new();
        if let Some(fingerprint) = config
            .idp
            .cert_fingerprint
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            let bytes = parse_fingerprint(fingerprint)
                .ok_or_else(|| fail("the IdP certificate fingerprint isn't hex".to_owned()))?;
            let algorithm = match config.idp.cert_fingerprint_algorithm {
                Some(algorithm) => algorithm,
                None => match bytes.len() {
                    20 => DigestAlgorithm::Sha1,
                    32 => DigestAlgorithm::Sha256,
                    48 => DigestAlgorithm::Sha384,
                    64 => DigestAlgorithm::Sha512,
                    _ => {
                        return Err(fail(
                            "the IdP certificate fingerprint has an unexpected length".to_owned(),
                        ));
                    }
                },
            };
            if bytes.len() != algorithm.len() {
                return Err(fail(
                    "the IdP certificate fingerprint doesn't match its algorithm".to_owned(),
                ));
            }
            if algorithm.is_sha1() && !config.security.allow_sha1 {
                return Err(fail(format!(
                    "the IdP certificate fingerprint is SHA-1, which isn't allowed; give the certificate, a SHA-256 fingerprint, or set {}ALLOW_SHA1=true",
                    crate::config::env_prefix(name)
                )));
            }
            fingerprints.push((algorithm, bytes));
        }
        if signing.is_empty() && fingerprints.is_empty() {
            return Err(fail(format!(
                "there is no IdP certificate to check signatures with; set {}IDP_X509 or {}IDP_CERT_FINGERPRINT",
                crate::config::env_prefix(name),
                crate::config::env_prefix(name)
            )));
        }

        let mut encryption = None;
        for text in &config.idp.x509_certs_encryption {
            let text = read_value(text, base_path).map_err(&fail)?;
            let certificates = Certificate::parse_all(&text)
                .map_err(|message| fail(format!("the IdP encryption certificate: {message}")))?;
            encryption = encryption.or_else(|| certificates.into_iter().next());
        }
        let encryption = encryption.or_else(|| signing.first().cloned());

        let read_certificate =
            |value: &Option<String>, what: &str| -> Result<Option<Certificate>, Error> {
                match value.as_deref().filter(|value| !value.trim().is_empty()) {
                    None => Ok(None),
                    Some(text) => {
                        let text = read_value(text, base_path).map_err(&fail)?;
                        let mut certificates = Certificate::parse_all(&text)
                            .map_err(|message| fail(format!("{what}: {message}")))?;
                        Ok(Some(certificates.remove(0)))
                    }
                }
            };
        let sp_cert = read_certificate(&config.sp.x509_cert, "the SP certificate")?;
        let sp_cert_new = read_certificate(&config.sp.x509_cert_new, "the new SP certificate")?;
        let sp_key = match config
            .sp
            .private_key
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            None => None,
            Some(text) => {
                let text = read_value(text, base_path).map_err(&fail)?;
                Some(
                    PrivateKey::parse(&text)
                        .map_err(|message| fail(format!("the SP private key: {message}")))?,
                )
            }
        };
        if let (Some(key), Some(certificate)) = (&sp_key, &sp_cert)
            && !key.matches(certificate)
        {
            return Err(fail(
                "the SP private key doesn't belong to the SP certificate".to_owned(),
            ));
        }

        let security = &config.security;
        let prefix_name = crate::config::env_prefix(name);
        let signs = [
            (security.authn_requests_signed, "AUTHN_REQUESTS_SIGNED"),
            (security.logout_request_signed, "LOGOUT_REQUEST_SIGNED"),
            (security.logout_response_signed, "LOGOUT_RESPONSE_SIGNED"),
            (security.sign_metadata, "SIGN_METADATA"),
        ];
        for (on, variable) in signs {
            if on && (sp_key.is_none() || sp_cert.is_none()) {
                return Err(fail(format!(
                    "{prefix_name}{variable} needs the SP certificate and private key ({prefix_name}SP_X509 and {prefix_name}SP_PRIVATEKEY)"
                )));
            }
        }
        let decrypts = [
            (
                security.want_assertions_encrypted,
                "WANT_ASSERTIONS_ENCRYPTED",
            ),
            (security.want_name_id_encrypted, "WANT_NAMEID_ENCRYPTED"),
        ];
        for (on, variable) in decrypts {
            if on && sp_key.is_none() {
                return Err(fail(format!(
                    "{prefix_name}{variable} needs the SP private key ({prefix_name}SP_PRIVATEKEY) to decrypt with"
                )));
            }
        }
        if security.name_id_encrypted && encryption.is_none() {
            return Err(fail(format!(
                "{prefix_name}NAMEID_ENCRYPTED needs an IdP certificate to encrypt for ({prefix_name}IDP_X509_ENCRYPTION or {prefix_name}IDP_X509)"
            )));
        }
        if security.signature_algorithm.is_sha1() && !security.allow_sha1 {
            return Err(fail(format!(
                "{prefix_name}SIGNATURE_ALGORITHM is SHA-1; set {prefix_name}ALLOW_SHA1=true to sign with it"
            )));
        }
        if security.digest_algorithm.is_sha1() && !security.allow_sha1 {
            return Err(fail(format!(
                "{prefix_name}DIGEST_ALGORITHM is SHA-1; set {prefix_name}ALLOW_SHA1=true to use it"
            )));
        }

        Ok(Self(Arc::new(Inner {
            name: name.to_owned(),
            config,
            sp_entity_id,
            acs_url,
            sls_url,
            signing,
            fingerprints,
            encryption,
            sp_cert,
            sp_cert_new,
            sp_key,
            limits,
        })))
    }

    /// The identity provider's name, as in the routes.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The settings it was made from, with what its metadata file gave.
    #[must_use]
    pub fn config(&self) -> &IdpConfig {
        &self.0.config
    }

    /// The application's entity ID for this identity provider.
    #[must_use]
    pub fn sp_entity_id(&self) -> &str {
        &self.0.sp_entity_id
    }

    /// The URL the identity provider posts responses to.
    #[must_use]
    pub fn acs_url(&self) -> &str {
        &self.0.acs_url
    }

    /// The URL the identity provider sends logout messages to.
    #[must_use]
    pub fn sls_url(&self) -> &str {
        &self.0.sls_url
    }

    /// The trust anchors for signatures.
    pub(crate) fn trust(&self) -> crate::xml::dsig::Trust<'_> {
        crate::xml::dsig::Trust {
            certificates: &self.0.signing,
            fingerprints: &self.0.fingerprints,
            allow_sha1: self.0.config.security.allow_sha1,
        }
    }

    /// The application's SAML metadata for this identity provider: what to give the identity
    /// provider when you set the application up there. Signed when `SIGN_METADATA` is on.
    ///
    /// # Errors
    ///
    /// Fails when signing fails.
    pub fn metadata(&self) -> Result<String, Error> {
        self.metadata_at(crate::time::now())
    }

    pub(crate) fn metadata_at(&self, now: i64) -> Result<String, Error> {
        let config = &self.0.config;
        let security = &config.security;
        let id = crate::messages::new_id();

        let mut xml = String::new();
        xml.push_str("<?xml version=\"1.0\"?>\n");
        xml.push_str(&format!(
            "<md:EntityDescriptor xmlns:md=\"urn:oasis:names:tc:SAML:2.0:metadata\" ID=\"{id}\" validUntil=\"{}\" cacheDuration=\"PT{METADATA_CACHE_SECONDS}S\" entityID=\"{}\">",
            crate::time::format(now + METADATA_VALID_FOR),
            escape_attribute(&self.0.sp_entity_id)
        ));
        xml.push_str(&format!(
            "<md:SPSSODescriptor AuthnRequestsSigned=\"{}\" WantAssertionsSigned=\"{}\" protocolSupportEnumeration=\"urn:oasis:names:tc:SAML:2.0:protocol\">",
            security.authn_requests_signed, security.want_assertions_signed
        ));
        let publish_encryption =
            security.want_assertions_encrypted || security.want_name_id_encrypted;
        for certificate in [&self.0.sp_cert_new, &self.0.sp_cert].into_iter().flatten() {
            xml.push_str(&key_descriptor("signing", certificate));
            if publish_encryption {
                xml.push_str(&key_descriptor("encryption", certificate));
            }
        }
        xml.push_str(&format!(
            "<md:SingleLogoutService Binding=\"{}\" Location=\"{}\"/>",
            config.sp.sls_binding.uri(),
            escape_attribute(&self.0.sls_url)
        ));
        xml.push_str(&format!(
            "<md:NameIDFormat>{}</md:NameIDFormat>",
            escape_text(&config.sp.name_id_format)
        ));
        xml.push_str(&format!(
            "<md:AssertionConsumerService Binding=\"{}\" Location=\"{}\" index=\"1\"/>",
            Binding::HttpPost.uri(),
            escape_attribute(&self.0.acs_url)
        ));
        if let Some(service) = &config.sp.attribute_consuming_service {
            xml.push_str("<md:AttributeConsumingService index=\"1\">");
            xml.push_str(&format!(
                "<md:ServiceName xml:lang=\"en\">{}</md:ServiceName>",
                escape_text(&service.service_name)
            ));
            if let Some(description) = &service.service_description {
                xml.push_str(&format!(
                    "<md:ServiceDescription xml:lang=\"en\">{}</md:ServiceDescription>",
                    escape_text(description)
                ));
            }
            for attribute in &service.requested_attributes {
                xml.push_str(&format!(
                    "<md:RequestedAttribute Name=\"{}\"",
                    escape_attribute(&attribute.name)
                ));
                if let Some(format) = &attribute.name_format {
                    xml.push_str(&format!(" NameFormat=\"{}\"", escape_attribute(format)));
                }
                if let Some(friendly) = &attribute.friendly_name {
                    xml.push_str(&format!(" FriendlyName=\"{}\"", escape_attribute(friendly)));
                }
                xml.push_str(&format!(" isRequired=\"{}\"", attribute.is_required));
                if attribute.values.is_empty() {
                    xml.push_str("/>");
                } else {
                    xml.push('>');
                    for value in &attribute.values {
                        xml.push_str(&format!(
                            "<saml:AttributeValue xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\">{}</saml:AttributeValue>",
                            escape_text(value)
                        ));
                    }
                    xml.push_str("</md:RequestedAttribute>");
                }
            }
            xml.push_str("</md:AttributeConsumingService>");
        }
        xml.push_str("</md:SPSSODescriptor>");
        if let Some(organization) = &config.organization {
            let lang = escape_attribute(&organization.lang);
            xml.push_str(&format!(
                "<md:Organization><md:OrganizationName xml:lang=\"{lang}\">{}</md:OrganizationName><md:OrganizationDisplayName xml:lang=\"{lang}\">{}</md:OrganizationDisplayName><md:OrganizationURL xml:lang=\"{lang}\">{}</md:OrganizationURL></md:Organization>",
                escape_text(&organization.name),
                escape_text(&organization.display_name),
                escape_text(&organization.url)
            ));
        }
        for contact in &config.contacts {
            xml.push_str(&format!(
                "<md:ContactPerson contactType=\"{}\"><md:GivenName>{}</md:GivenName><md:EmailAddress>{}</md:EmailAddress></md:ContactPerson>",
                escape_attribute(&contact.kind),
                escape_text(&contact.given_name),
                escape_text(&contact.email)
            ));
        }
        xml.push_str("</md:EntityDescriptor>\n");

        if security.sign_metadata {
            let (Some(key), Some(certificate)) = (&self.0.sp_key, &self.0.sp_cert) else {
                return Err(Error::config(
                    &self.0.name,
                    "signing the metadata needs the SP key and certificate",
                ));
            };
            xml = crate::xml::dsig::sign(
                &xml,
                &id,
                key,
                Some(certificate),
                security.signature_algorithm,
                security.digest_algorithm,
            )
            .map_err(|message| {
                Error::config(
                    &self.0.name,
                    format!("the metadata couldn't be signed: {message}"),
                )
            })?;
        }
        Ok(xml)
    }
}

fn key_descriptor(usage: &str, certificate: &Certificate) -> String {
    format!(
        "<md:KeyDescriptor use=\"{usage}\"><ds:KeyInfo xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"><ds:X509Data><ds:X509Certificate>{}</ds:X509Certificate></ds:X509Data></ds:KeyInfo></md:KeyDescriptor>",
        certificate.base64()
    )
}

/// The settings given in code or the environment win over the metadata file's.
fn merge(
    explicit: IdentityProviderConfig,
    metadata: IdentityProviderConfig,
) -> IdentityProviderConfig {
    let explicit_sso = !explicit.sso_url.is_empty();
    let explicit_slo = explicit.slo_url.is_some();
    IdentityProviderConfig {
        entity_id: if explicit.entity_id.is_empty() {
            metadata.entity_id
        } else {
            explicit.entity_id
        },
        sso_url: if explicit.sso_url.is_empty() {
            metadata.sso_url
        } else {
            explicit.sso_url
        },
        sso_binding: if explicit_sso {
            explicit.sso_binding
        } else {
            metadata.sso_binding
        },
        slo_url: explicit.slo_url.or(metadata.slo_url),
        slo_response_url: explicit.slo_response_url.or(metadata.slo_response_url),
        slo_binding: if explicit_slo {
            explicit.slo_binding
        } else {
            metadata.slo_binding
        },
        x509_certs: if explicit.x509_certs.is_empty() {
            metadata.x509_certs
        } else {
            explicit.x509_certs
        },
        x509_certs_encryption: if explicit.x509_certs_encryption.is_empty() {
            metadata.x509_certs_encryption
        } else {
            explicit.x509_certs_encryption
        },
        cert_fingerprint: explicit.cert_fingerprint,
        cert_fingerprint_algorithm: explicit.cert_fingerprint_algorithm,
        metadata: explicit.metadata,
        metadata_entity_id: explicit.metadata_entity_id,
    }
}

impl IdentityProviderConfig {
    /// Read an identity provider's settings from its SAML metadata: the entity ID, the single
    /// sign-on and logout URLs (HTTP-Redirect preferred, HTTP-POST otherwise) and the signing
    /// and encryption certificates. With several entities in the file, `entity_id` picks one;
    /// without it, the first identity provider is read.
    ///
    /// ```
    /// use laravel_saml::IdentityProviderConfig;
    ///
    /// let metadata = r#"<md:EntityDescriptor xmlns:md="urn:oasis:names:tc:SAML:2.0:metadata" entityID="https://idp.example.com">
    ///   <md:IDPSSODescriptor protocolSupportEnumeration="urn:oasis:names:tc:SAML:2.0:protocol">
    ///     <md:SingleSignOnService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect" Location="https://idp.example.com/sso"/>
    ///   </md:IDPSSODescriptor>
    /// </md:EntityDescriptor>"#;
    ///
    /// let idp = IdentityProviderConfig::from_metadata(metadata, None)?;
    /// assert_eq!(idp.entity_id, "https://idp.example.com");
    /// assert_eq!(idp.sso_url, "https://idp.example.com/sso");
    /// # Ok::<(), String>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the XML doesn't parse or holds no identity provider with single sign-on.
    pub fn from_metadata(xml: &str, entity_id: Option<&str>) -> Result<Self, String> {
        Self::parse_metadata(xml, entity_id, Binding::HttpRedirect, Binding::HttpRedirect)
    }

    /// Read metadata, preferring these bindings for the single sign-on and logout endpoints.
    pub(crate) fn parse_metadata(
        xml: &str,
        entity_id: Option<&str>,
        sso: Binding,
        slo: Binding,
    ) -> Result<Self, String> {
        let document =
            xml::parse_with(xml, xml::Limits::LOCAL).map_err(|invalid| invalid.reason)?;
        let entity = document
            .descendants()
            .filter(|node| is(*node, NS_MD, "EntityDescriptor"))
            .filter(|node| children(*node, NS_MD, "IDPSSODescriptor").next().is_some())
            .find(|node| entity_id.is_none_or(|wanted| node.attribute("entityID") == Some(wanted)))
            .ok_or_else(|| match entity_id {
                Some(wanted) => {
                    format!("it has no identity provider with the entity ID `{wanted}`")
                }
                None => "it has no identity provider (IDPSSODescriptor)".to_owned(),
            })?;
        let descriptor = children(entity, NS_MD, "IDPSSODescriptor")
            .next()
            .expect("filtered above");

        let endpoint =
            |name: &'static str, preferred: Binding| -> Option<(String, Binding, Option<String>)> {
                let endpoints: Vec<Node<'_, '_>> = children(descriptor, NS_MD, name).collect();
                let other = if preferred == Binding::HttpRedirect {
                    Binding::HttpPost
                } else {
                    Binding::HttpRedirect
                };
                [preferred, other].into_iter().find_map(|binding| {
                    endpoints
                        .iter()
                        .find(|endpoint| endpoint.attribute("Binding") == Some(binding.uri()))
                        .and_then(|endpoint| {
                            Some((
                                endpoint.attribute("Location")?.to_owned(),
                                binding,
                                endpoint.attribute("ResponseLocation").map(str::to_owned),
                            ))
                        })
                })
            };

        let (sso_url, sso_binding, _) = endpoint("SingleSignOnService", sso)
            .ok_or("its identity provider has no HTTP-Redirect or HTTP-POST SingleSignOnService")?;
        let slo = endpoint("SingleLogoutService", slo);

        let mut signing = Vec::new();
        let mut encryption = Vec::new();
        for key in children(descriptor, NS_MD, "KeyDescriptor") {
            let usage = key.attribute("use");
            for certificate in key
                .descendants()
                .filter(|node| is(*node, NS_DS, "X509Certificate"))
            {
                let body: String = xml::text(certificate)
                    .map_err(|invalid| invalid.reason)?
                    .chars()
                    .filter(|c| !c.is_ascii_whitespace())
                    .collect();
                if usage != Some("encryption") {
                    signing.push(body.clone());
                }
                if usage != Some("signing") {
                    encryption.push(body);
                }
            }
        }

        Ok(Self {
            entity_id: entity.attribute("entityID").unwrap_or_default().to_owned(),
            sso_url,
            sso_binding,
            slo_url: slo.as_ref().map(|(url, ..)| url.clone()),
            slo_response_url: slo.as_ref().and_then(|(_, _, response)| response.clone()),
            slo_binding: slo.map_or(Binding::HttpRedirect, |(_, binding, _)| binding),
            x509_certs: signing,
            x509_certs_encryption: encryption,
            cert_fingerprint: None,
            cert_fingerprint_algorithm: None,
            metadata: None,
            metadata_entity_id: None,
        })
    }
}

/// A key, certificate or metadata value: inline, or `file://path` (relative to the
/// application's base path), or an absolute path.
pub(crate) fn read_value(value: &str, base_path: &Path) -> Result<String, String> {
    let path = if let Some(path) = value.strip_prefix("file://") {
        Some(path)
    } else if value.starts_with('/') && !value.contains('\n') && Path::new(value).is_file() {
        Some(value)
    } else {
        None
    };
    let Some(path) = path else {
        return Ok(value.to_owned());
    };
    let full = if Path::new(path).is_absolute() {
        Path::new(path).to_path_buf()
    } else {
        base_path.join(path)
    };
    std::fs::read_to_string(&full)
        .map_err(|error| format!("`{}` can't be read: {error}", full.display()))
}

/// What a route segment may hold unescaped.
const SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.');

/// Escape a route segment.
fn encode_segment(segment: &str) -> String {
    percent_encoding::utf8_percent_encode(segment, SEGMENT).to_string()
}

fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && url.len() > "http://".len()
}

/// The format to put in a NameID, leaving out `unspecified`.
pub(crate) fn name_id_format(format: Option<&str>) -> Option<&str> {
    format.filter(|format| !format.is_empty() && *format != NAMEID_UNSPECIFIED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(dir: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/{dir}/idp-metadata.xml",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn metadata_of_simplesamlphp_and_pysaml2_is_read() {
        for (dir, entity, sso, slo) in [
            (
                "ssp",
                "http://127.0.0.1:8899/simplesaml/idp",
                "http://127.0.0.1:8899/simplesaml/module.php/saml/idp/singleSignOnService",
                "http://127.0.0.1:8899/simplesaml/module.php/saml/idp/singleLogout",
            ),
            (
                "pysaml",
                "http://127.0.0.1:8898/idp",
                "http://127.0.0.1:8898/sso/redirect",
                "http://127.0.0.1:8898/slo/redirect",
            ),
        ] {
            let idp = IdentityProviderConfig::from_metadata(&metadata(dir), None).unwrap();
            assert_eq!(idp.entity_id, entity);
            assert_eq!(
                (idp.sso_url.as_str(), idp.sso_binding),
                (sso, Binding::HttpRedirect)
            );
            assert_eq!(
                (idp.slo_url.as_deref(), idp.slo_binding),
                (Some(slo), Binding::HttpRedirect)
            );
            assert_eq!(idp.x509_certs.len(), 1, "{dir}");
            Certificate::parse_all(&idp.x509_certs[0]).unwrap();
            assert_eq!(idp.x509_certs_encryption.len(), 1, "{dir}");
        }

        // The POST endpoints when they are preferred.
        let post = IdentityProviderConfig::parse_metadata(
            &metadata("pysaml"),
            None,
            Binding::HttpPost,
            Binding::HttpPost,
        )
        .unwrap();
        assert_eq!(
            (post.sso_url.as_str(), post.sso_binding),
            ("http://127.0.0.1:8898/sso/post", Binding::HttpPost)
        );
        assert_eq!(
            post.slo_url.as_deref(),
            Some("http://127.0.0.1:8898/slo/post")
        );
    }

    #[test]
    fn metadata_picks_the_entity_asked_for() {
        let ssp = metadata("ssp");
        let ssp = &ssp[ssp.find("<md:EntityDescriptor").unwrap()..];
        let pysaml = metadata("pysaml");
        let pysaml = &pysaml[pysaml.find("<ns0:EntityDescriptor").unwrap()..];
        let both = format!(
            "<md:EntitiesDescriptor xmlns:md=\"urn:oasis:names:tc:SAML:2.0:metadata\">{ssp}{pysaml}</md:EntitiesDescriptor>"
        );
        assert_eq!(
            IdentityProviderConfig::from_metadata(&both, None)
                .unwrap()
                .entity_id,
            "http://127.0.0.1:8899/simplesaml/idp"
        );
        let picked =
            IdentityProviderConfig::from_metadata(&both, Some("http://127.0.0.1:8898/idp"))
                .unwrap();
        assert_eq!(picked.sso_url, "http://127.0.0.1:8898/sso/redirect");
        assert!(
            IdentityProviderConfig::from_metadata(&both, Some("https://other.example")).is_err()
        );
        assert!(IdentityProviderConfig::from_metadata("<!DOCTYPE x><x/>", None).is_err());
    }
}
