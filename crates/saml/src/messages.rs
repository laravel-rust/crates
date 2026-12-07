//! The protocol messages besides the response: login and logout requests, logout responses.

use roxmltree::Node;
use serde::{Deserialize, Serialize};

use crate::binding::Received;
use crate::config::{NAMEID_ENCRYPTED, NAMEID_ENTITY, RequestedAuthnContext};
use crate::crypto::{hex, random_bytes};
use crate::error::{Error, Invalid, quoted};
use crate::idp::{Idp, name_id_format};
use crate::xml::{
    self, NS_DS, NS_SAML, NS_SAMLP, children, dsig, elements, escape_attribute, escape_text, is,
    only_child,
};

/// `urn:oasis:names:tc:SAML:2.0:status:Success`.
pub(crate) const STATUS_SUCCESS: &str = "urn:oasis:names:tc:SAML:2.0:status:Success";

/// A new message ID: an underscore and 160 random bits in hex.
pub(crate) fn new_id() -> String {
    format!("_{}", hex(&random_bytes(20)))
}

/// A NameID, as the identity provider sent it and as a logout request repeats it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NameId {
    pub(crate) value: String,
    pub(crate) format: Option<String>,
    pub(crate) name_qualifier: Option<String>,
    pub(crate) sp_name_qualifier: Option<String>,
}

impl NameId {
    /// Read a `saml:NameID` element.
    pub(crate) fn read(node: Node<'_, '_>) -> Result<Self, Invalid> {
        Ok(Self {
            value: xml::text(node)?,
            format: node.attribute("Format").map(str::to_owned),
            name_qualifier: node.attribute("NameQualifier").map(str::to_owned),
            sp_name_qualifier: node.attribute("SPNameQualifier").map(str::to_owned),
        })
    }

    fn to_xml(&self) -> String {
        let format = self.format.as_deref();
        let entity = format == Some(NAMEID_ENTITY);
        let mut attributes = String::new();
        if !entity {
            if let Some(qualifier) = &self.name_qualifier {
                attributes.push_str(&format!(
                    " NameQualifier=\"{}\"",
                    escape_attribute(qualifier)
                ));
            }
            if let Some(qualifier) = &self.sp_name_qualifier {
                attributes.push_str(&format!(
                    " SPNameQualifier=\"{}\"",
                    escape_attribute(qualifier)
                ));
            }
        }
        if let Some(format) = name_id_format(format) {
            attributes.push_str(&format!(" Format=\"{}\"", escape_attribute(format)));
        }
        format!(
            "<saml:NameID xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\"{attributes}>{}</saml:NameID>",
            escape_text(&self.value)
        )
    }
}

/// Options of a login request.
#[derive(Debug, Clone, Default)]
pub(crate) struct AuthnOptions {
    pub(crate) force_authn: bool,
    pub(crate) is_passive: bool,
    pub(crate) skip_name_id_policy: bool,
    pub(crate) subject: Option<String>,
}

/// An `AuthnRequest`: its ID and XML.
pub(crate) fn authn_request(idp: &Idp, options: &AuthnOptions, now: i64) -> (String, String) {
    let config = idp.config();
    let security = &config.security;
    let id = new_id();

    let mut attributes = format!(" ID=\"{id}\" Version=\"2.0\"");
    if let Some(organization) = &config.organization
        && !organization.display_name.is_empty()
    {
        attributes.push_str(&format!(
            " ProviderName=\"{}\"",
            escape_attribute(&organization.display_name)
        ));
    }
    if options.force_authn {
        attributes.push_str(" ForceAuthn=\"true\"");
    }
    if options.is_passive {
        attributes.push_str(" IsPassive=\"true\"");
    }
    attributes.push_str(&format!(
        " IssueInstant=\"{}\" Destination=\"{}\" ProtocolBinding=\"{}\" AssertionConsumerServiceURL=\"{}\"",
        crate::time::format(now),
        escape_attribute(&config.idp.sso_url),
        crate::config::Binding::HttpPost.uri(),
        escape_attribute(idp.acs_url())
    ));

    let mut body = format!(
        "<saml:Issuer>{}</saml:Issuer>",
        escape_text(idp.sp_entity_id())
    );
    if let Some(subject) = &options.subject {
        body.push_str(&format!(
            "<saml:Subject><saml:NameID Format=\"{}\">{}</saml:NameID><saml:SubjectConfirmation Method=\"urn:oasis:names:tc:SAML:2.0:cm:bearer\"/></saml:Subject>",
            escape_attribute(&config.sp.name_id_format),
            escape_text(subject)
        ));
    }
    if !options.skip_name_id_policy {
        let format = if security.want_name_id_encrypted {
            NAMEID_ENCRYPTED
        } else {
            config.sp.name_id_format.as_str()
        };
        body.push_str(&format!(
            "<samlp:NameIDPolicy Format=\"{}\" AllowCreate=\"true\"/>",
            escape_attribute(format)
        ));
    }
    if let RequestedAuthnContext::Classes(classes) = &security.requested_authn_context
        && !classes.is_empty()
    {
        body.push_str(&format!(
            "<samlp:RequestedAuthnContext Comparison=\"{}\">",
            security.requested_authn_context_comparison.as_str()
        ));
        for class in classes {
            body.push_str(&format!(
                "<saml:AuthnContextClassRef>{}</saml:AuthnContextClassRef>",
                escape_text(class)
            ));
        }
        body.push_str("</samlp:RequestedAuthnContext>");
    }

    let xml = format!(
        "<samlp:AuthnRequest xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\"{attributes}>{body}</samlp:AuthnRequest>"
    );
    (id, xml)
}

/// A `LogoutRequest` for the user's NameID and session: its ID and XML.
pub(crate) fn logout_request(
    idp: &Idp,
    name_id: Option<&NameId>,
    session_index: Option<&str>,
    now: i64,
) -> Result<(String, String), Error> {
    let config = idp.config();
    let id = new_id();
    let destination = config.idp.slo_url.clone().unwrap_or_default();

    // Without a NameID, the request names the identity provider itself, as php-saml does.
    let fallback;
    let name_id = match name_id {
        Some(name_id) => name_id,
        None => {
            fallback = NameId {
                value: config.idp.entity_id.clone(),
                format: Some(NAMEID_ENTITY.to_owned()),
                name_qualifier: None,
                sp_name_qualifier: None,
            };
            &fallback
        }
    };
    let name_id_xml = if config.security.name_id_encrypted {
        let certificate = idp.inner().encryption.as_ref().ok_or_else(|| {
            Error::config(
                idp.name(),
                "there is no IdP certificate to encrypt the NameID for",
            )
        })?;
        let encrypted = xml::enc::encrypt(
            &name_id.to_xml(),
            certificate,
            config.security.encryption_algorithm,
        )
        .map_err(|message| {
            Error::config(
                idp.name(),
                format!("the NameID couldn't be encrypted: {message}"),
            )
        })?;
        format!("<saml:EncryptedID>{encrypted}</saml:EncryptedID>")
    } else {
        name_id.to_xml()
    };
    let session = session_index.map_or_else(String::new, |index| {
        format!(
            "<samlp:SessionIndex>{}</samlp:SessionIndex>",
            escape_text(index)
        )
    });

    let xml = format!(
        "<samlp:LogoutRequest xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ID=\"{id}\" Version=\"2.0\" IssueInstant=\"{}\" Destination=\"{}\"><saml:Issuer>{}</saml:Issuer>{name_id_xml}{session}</samlp:LogoutRequest>",
        crate::time::format(now),
        escape_attribute(&destination),
        escape_text(idp.sp_entity_id()),
    );
    Ok((id, xml))
}

/// A `LogoutResponse` to the request `in_response_to`: its ID and XML.
pub(crate) fn logout_response(
    idp: &Idp,
    in_response_to: &str,
    status: &str,
    now: i64,
) -> (String, String) {
    let config = idp.config();
    let id = new_id();
    let destination = config
        .idp
        .slo_response_url
        .clone()
        .or_else(|| config.idp.slo_url.clone())
        .unwrap_or_default();
    let xml = format!(
        "<samlp:LogoutResponse xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ID=\"{id}\" Version=\"2.0\" IssueInstant=\"{}\" Destination=\"{}\" InResponseTo=\"{}\"><saml:Issuer>{}</saml:Issuer><samlp:Status><samlp:StatusCode Value=\"{}\"/></samlp:Status></samlp:LogoutResponse>",
        crate::time::format(now),
        escape_attribute(&destination),
        escape_attribute(in_response_to),
        escape_text(idp.sp_entity_id()),
        escape_attribute(status),
    );
    (id, xml)
}

/// The parts every protocol message from the identity provider shares, checked.
struct Checked<'a, 'input> {
    root: Node<'a, 'input>,
    id: String,
    /// Whether a verified signature covers the message.
    signed: bool,
}

/// Check what every message from the identity provider needs: the root element, version, ID,
/// issue instant, issuer, signature (query string or XML) and destination.
fn check_message<'a, 'input>(
    document: &'a roxmltree::Document<'input>,
    received: &Received,
    idp: &Idp,
    name: &'static str,
) -> Result<Checked<'a, 'input>, Invalid> {
    let root = document.root_element();
    if !is(root, NS_SAMLP, name) {
        return Err(Invalid::new(
            "invalid_xml",
            format!("the message isn't a {name}"),
        ));
    }
    if root.attribute("Version") != Some("2.0") {
        return Err(Invalid::new(
            "unsupported_version",
            format!("the {name} isn't SAML 2.0"),
        ));
    }
    let id = root
        .attribute("ID")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Invalid::new("missing_id", format!("the {name} has no ID")))?
        .to_owned();
    root.attribute("IssueInstant")
        .and_then(crate::time::parse)
        .ok_or_else(|| {
            Invalid::new(
                "invalid_xml",
                format!("the {name} has no valid IssueInstant"),
            )
        })?;
    xml::ensure_unique_ids(document)?;

    // Every signature in the message: only the root's own counts, and only with HTTP-POST.
    let signatures: Vec<_> = document
        .descendants()
        .filter(|node| is(*node, NS_DS, "Signature"))
        .collect();
    let root_signature = dsig::signature_of(root)?;
    if signatures.len() > usize::from(root_signature.is_some()) {
        return Err(Invalid::new(
            "wrong_signature",
            format!("the {name} has a signature in an unexpected place"),
        ));
    }

    let security = &idp.config().security;
    let signed = if received.redirect {
        match &received.query_signature {
            Some(signature) => {
                if idp.inner().signing.is_empty() {
                    return Err(Invalid::new(
                        "invalid_signature",
                        "checking a query string signature needs the IdP certificate; a fingerprint isn't enough",
                    ));
                }
                if !signature.verify(&idp.inner().signing) {
                    return Err(Invalid::new(
                        "invalid_signature",
                        format!("the {name}'s query string signature isn't valid"),
                    ));
                }
                true
            }
            None => false,
        }
    } else {
        match root_signature {
            Some(signature) => {
                dsig::verify(document, signature, idp.trust())?;
                true
            }
            None => false,
        }
    };
    let required = if name == "LogoutRequest" {
        security.want_logout_requests_signed
    } else {
        security.want_messages_signed
    };
    if required && !signed {
        return Err(Invalid::new(
            "no_signed_message",
            format!("the {name} isn't signed, and the application requires it"),
        ));
    }

    let issuer = only_child(root, NS_SAML, "Issuer")?
        .ok_or_else(|| Invalid::new("wrong_issuer", format!("the {name} has no Issuer")))?;
    let issuer = xml::text(issuer)?;
    if issuer.trim() != idp.config().idp.entity_id {
        return Err(Invalid::new(
            "wrong_issuer",
            format!(
                "the {name} comes from `{}`, not from `{}`",
                quoted(issuer.trim()),
                idp.config().idp.entity_id
            ),
        ));
    }

    match root.attribute("Destination") {
        Some(destination) if destination.trim() != idp.sls_url() => {
            return Err(Invalid::new(
                "wrong_destination",
                format!(
                    "the {name} was sent to `{}`, not to `{}`",
                    quoted(destination.trim()),
                    idp.sls_url()
                ),
            ));
        }
        None if signed => {
            return Err(Invalid::new(
                "missing_destination",
                format!("the signed {name} has no Destination"),
            ));
        }
        _ => {}
    }

    Ok(Checked { root, id, signed })
}

/// How long after it was issued a logout request is accepted, before the clock skew.
pub(crate) const LOGOUT_REQUEST_LIFETIME: i64 = 300;

/// A logout request from the identity provider, checked.
#[derive(Debug, Clone)]
pub(crate) struct IncomingLogoutRequest {
    pub(crate) id: String,
    pub(crate) name_id: NameId,
    pub(crate) session_indexes: Vec<String>,
    /// Whether a verified signature covers it.
    pub(crate) signed: bool,
    /// Until when it could be used again, for the replay cache.
    pub(crate) valid_until: i64,
}

/// Check a `LogoutRequest`.
pub(crate) fn read_logout_request(
    received: &Received,
    idp: &Idp,
    now: i64,
) -> Result<IncomingLogoutRequest, Invalid> {
    let document = xml::parse_with(&received.xml, idp.inner().limits)?;
    let Checked { root, id, signed } = check_message(&document, received, idp, "LogoutRequest")?;
    let skew =
        i64::try_from(idp.config().security.allowed_clock_skew.as_secs()).unwrap_or(i64::MAX);

    // Fresh: issued in the last few minutes, and not past its NotOnOrAfter.
    let issued = root
        .attribute("IssueInstant")
        .and_then(crate::time::parse)
        .ok_or_else(|| {
            Invalid::new("invalid_xml", "the LogoutRequest has no valid IssueInstant")
        })?;
    if issued.saturating_sub(skew) > now {
        return Err(Invalid::new(
            "not_yet_valid",
            "the LogoutRequest was issued in the future; check the clocks",
        ));
    }
    let mut valid_until = issued.saturating_add(LOGOUT_REQUEST_LIFETIME);
    if let Some(not_on_or_after) = root.attribute("NotOnOrAfter") {
        let limit = crate::time::parse(not_on_or_after).ok_or_else(|| {
            Invalid::new(
                "invalid_xml",
                "the LogoutRequest's NotOnOrAfter isn't a time",
            )
        })?;
        valid_until = valid_until.min(limit);
    }
    let valid_until = valid_until.saturating_add(skew);
    if now >= valid_until {
        return Err(Invalid::new(
            "expired",
            "the LogoutRequest has expired; check the clocks",
        ));
    }

    let name_id = match (
        only_child(root, NS_SAML, "NameID")?,
        only_child(root, NS_SAML, "EncryptedID")?,
    ) {
        (Some(name_id), None) => NameId::read(name_id)?,
        (None, Some(encrypted)) => {
            let key = idp.inner().sp_key.as_ref().ok_or_else(|| {
                Invalid::new(
                    "decryption_failed",
                    "the NameID is encrypted, and there is no SP private key",
                )
            })?;
            // Whether a changed CBC ciphertext logs someone out would tell an attacker whether it
            // decrypted to XML, and so the plaintext a byte at a time: CBC only from signed requests.
            if !signed && xml::enc::uses_cbc(encrypted) {
                return Err(Invalid::new(
                    "encryption_algorithm_not_allowed",
                    "the LogoutRequest's NameID is encrypted with CBC, which is only read from a signed LogoutRequest",
                ));
            }
            let plaintext = xml::enc::decrypt(encrypted, key, idp.config().security.allow_cbc)?;
            decrypted_name_id(encrypted, &plaintext)?
        }
        _ => {
            return Err(Invalid::new(
                "no_nameid",
                "the LogoutRequest must hold one NameID",
            ));
        }
    };

    let session_indexes = children(root, NS_SAMLP, "SessionIndex")
        .map(xml::text)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(IncomingLogoutRequest {
        id,
        name_id,
        session_indexes,
        signed,
        valid_until,
    })
}

/// A logout response from the identity provider, checked.
#[derive(Debug, Clone)]
pub(crate) struct IncomingLogoutResponse {
    pub(crate) status: String,
}

/// Check a `LogoutResponse` to the request `expected`.
pub(crate) fn read_logout_response(
    received: &Received,
    idp: &Idp,
    expected: Option<&str>,
) -> Result<IncomingLogoutResponse, Invalid> {
    let document = xml::parse_with(&received.xml, idp.inner().limits)?;
    let Checked { root, .. } = check_message(&document, received, idp, "LogoutResponse")?;

    let in_response_to = root.attribute("InResponseTo");
    match (expected, in_response_to) {
        (Some(expected), Some(actual)) if expected == actual => {}
        (None, _) => {
            return Err(Invalid::new(
                "wrong_in_response_to",
                "a LogoutResponse came, but this browser has no logout waiting for one",
            ));
        }
        (Some(_), actual) => {
            return Err(Invalid::new(
                "wrong_in_response_to",
                format!(
                    "the LogoutResponse answers `{}`, not the logout request this browser sent",
                    actual.unwrap_or("nothing")
                ),
            ));
        }
    }

    let (status, _) = read_status(root)?;
    Ok(IncomingLogoutResponse { status })
}

/// The status code of a response, and the reason to report when it isn't success.
pub(crate) fn read_status(root: Node<'_, '_>) -> Result<(String, String), Invalid> {
    let status = only_child(root, NS_SAMLP, "Status")?
        .ok_or_else(|| Invalid::new("invalid_xml", "the message has no Status"))?;
    let code = only_child(status, NS_SAMLP, "StatusCode")?
        .ok_or_else(|| Invalid::new("invalid_xml", "the message's Status has no StatusCode"))?;
    let value = code.attribute("Value").unwrap_or_default().to_owned();

    // Everything here comes from a message that may not be signed: quoted, so it stays short
    // and on one line.
    let mut reason = quoted(value.rsplit(':').next().unwrap_or_default());
    if let Some(second) = elements(code).find(|node| is(*node, NS_SAMLP, "StatusCode")) {
        reason.push('/');
        reason.push_str(&quoted(
            second
                .attribute("Value")
                .unwrap_or_default()
                .rsplit(':')
                .next()
                .unwrap_or_default(),
        ));
    }
    if let Some(message) = only_child(status, NS_SAMLP, "StatusMessage")? {
        let message = quoted(&xml::string_value(message));
        reason.push_str(": ");
        reason.push_str(message.trim());
    }
    Ok((value, reason))
}

/// Parse a decrypted NameID in the namespaces of the element it was in.
pub(crate) fn decrypted_name_id(context: Node<'_, '_>, plaintext: &str) -> Result<NameId, Invalid> {
    // Every way the plaintext can be wrong reads the same, as decryption failures do.
    let failed = || Invalid::new("decryption_failed", xml::enc::FAILED);
    let wrapped = wrap(context, plaintext);
    let document = xml::parse(&wrapped).map_err(|_| failed())?;
    let mut inside = elements(document.root_element());
    let name_id = inside.next().filter(|node| is(*node, NS_SAML, "NameID"));
    if inside.next().is_some() || xml::only_elements(document.root_element()).is_err() {
        return Err(failed());
    }
    NameId::read(name_id.ok_or_else(failed)?).map_err(|_| failed())
}

/// Wrap decrypted XML in an element that declares the namespaces in scope where the
/// encrypted element was, so prefixes declared outside it still resolve.
pub(crate) fn wrap(context: Node<'_, '_>, plaintext: &str) -> String {
    let plaintext = plaintext.trim_start_matches('\u{feff}');
    let plaintext = match plaintext.strip_prefix("<?xml") {
        Some(rest) => rest.split_once("?>").map_or(plaintext, |(_, after)| after),
        None => plaintext,
    };
    // The prefixes the plaintext uses: in names, and in values such as `xsi:type="xs:string"`.
    // Only those are declared, so the message around the encrypted element can't make the
    // decrypted one larger.
    let mut used = std::collections::HashSet::new();
    let mut name_start = 0;
    for (index, byte) in plaintext.bytes().enumerate() {
        if byte == b':' {
            used.insert(&plaintext[name_start..index]);
            name_start = index + 1;
        } else if !(byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.')
            || byte >= 0x80)
        {
            name_start = index + 1;
        }
    }
    let mut wrapper = String::from("<laravel-saml-decrypted");
    for namespace in context.namespaces() {
        match namespace.name() {
            Some("xml") => {}
            Some(prefix) if used.contains(prefix) => wrapper.push_str(&format!(
                " xmlns:{prefix}=\"{}\"",
                escape_attribute(namespace.uri())
            )),
            Some(_) => {}
            None => wrapper.push_str(&format!(" xmlns=\"{}\"", escape_attribute(namespace.uri()))),
        }
    }
    wrapper.push('>');
    wrapper.push_str(plaintext);
    wrapper.push_str("</laravel-saml-decrypted>");
    wrapper
}
