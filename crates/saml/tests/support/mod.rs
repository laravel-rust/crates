//! Responses as an identity provider makes them, signed and encrypted with the test keys.

#![allow(dead_code)]

use laravel_saml::__private;
use laravel_saml::{DigestAlgorithm, EncryptionAlgorithm, SignatureAlgorithm};

pub const IDP_ENTITY: &str = "https://idp.test/acme";
pub const APP_URL: &str = "http://localhost";
pub const ACS_URL: &str = "http://localhost/saml2/acme/acs";
pub const SLS_URL: &str = "http://localhost/saml2/acme/sls";
pub const SP_ENTITY: &str = "http://localhost/saml2/acme/metadata";

/// A test key or certificate.
pub fn key(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/keys/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("the test key exists")
}

pub fn key_path(name: &str) -> String {
    format!("{}/tests/fixtures/keys/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// Unix seconds now.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
        .try_into()
        .expect("fits")
}

/// The ID attribute of a message's root element.
pub fn id_of(xml: &str) -> String {
    let start = xml.find(" ID=\"").expect("the message has an ID") + 5;
    let end = xml[start..].find('"').expect("the ID ends") + start;
    xml[start..end].to_owned()
}

/// A response with every value an application checks.
#[derive(Debug, Clone)]
pub struct Response {
    pub idp_entity: String,
    pub response_issuer: Option<String>,
    pub destination: Option<String>,
    pub recipient: String,
    pub audience: String,
    pub in_response_to: Option<String>,
    pub name_id: String,
    pub name_id_format: String,
    pub issue_instant: i64,
    pub not_before: i64,
    pub not_on_or_after: i64,
    pub confirmation_not_on_or_after: i64,
    pub session_index: String,
    pub attributes: Vec<(String, Vec<String>)>,
    pub response_id: String,
    pub assertion_id: String,
    pub status: String,
    pub sign_response: bool,
    pub sign_assertion: bool,
    pub encrypt: Option<EncryptionAlgorithm>,
    pub encrypt_name_id: bool,
    pub algorithm: SignatureAlgorithm,
    pub digest: DigestAlgorithm,
    pub key: String,
    pub certificate: String,
}

impl Response {
    pub fn new(in_response_to: Option<&str>) -> Self {
        let now = now();
        Self {
            idp_entity: IDP_ENTITY.to_owned(),
            response_issuer: Some(IDP_ENTITY.to_owned()),
            destination: Some(ACS_URL.to_owned()),
            recipient: ACS_URL.to_owned(),
            audience: SP_ENTITY.to_owned(),
            in_response_to: in_response_to.map(str::to_owned),
            name_id: "jdoe-1234".to_owned(),
            name_id_format: "urn:oasis:names:tc:SAML:2.0:nameid-format:persistent".to_owned(),
            issue_instant: now,
            not_before: now - 30,
            not_on_or_after: now + 300,
            confirmation_not_on_or_after: now + 300,
            session_index: "_session-1".to_owned(),
            attributes: vec![
                ("mail".to_owned(), vec!["jdoe@example.test".to_owned()]),
                ("displayName".to_owned(), vec!["Jane Doe".to_owned()]),
                (
                    "groups".to_owned(),
                    vec!["devs".to_owned(), "staff".to_owned()],
                ),
            ],
            response_id: format!("_r{}", unique()),
            assertion_id: format!("_a{}", unique()),
            status: "urn:oasis:names:tc:SAML:2.0:status:Success".to_owned(),
            sign_response: false,
            sign_assertion: true,
            encrypt: None,
            encrypt_name_id: false,
            algorithm: SignatureAlgorithm::RsaSha256,
            digest: DigestAlgorithm::Sha256,
            key: key("idp.key"),
            certificate: key("idp.crt"),
        }
    }

    fn in_response_to_attribute(&self) -> String {
        self.in_response_to
            .as_ref()
            .map_or_else(String::new, |id| format!(" InResponseTo=\"{id}\""))
    }

    /// The assertion, signed when asked.
    pub fn assertion(&self) -> String {
        let attributes: String = self
            .attributes
            .iter()
            .map(|(name, values)| {
                let values: String = values
                    .iter()
                    .map(|value| format!("<saml:AttributeValue xsi:type=\"xs:string\">{value}</saml:AttributeValue>"))
                    .collect();
                format!("<saml:Attribute Name=\"{name}\" NameFormat=\"urn:oasis:names:tc:SAML:2.0:attrname-format:basic\">{values}</saml:Attribute>")
            })
            .collect();
        let name_id = format!(
            "<saml:NameID Format=\"{}\" SPNameQualifier=\"{}\">{}</saml:NameID>",
            self.name_id_format, self.audience, self.name_id
        );
        let name_id = if self.encrypt_name_id {
            let encrypted =
                __private::encrypt(&name_id, &key("sp.crt"), EncryptionAlgorithm::Aes256Gcm)
                    .expect("encrypts");
            format!("<saml:EncryptedID>{encrypted}</saml:EncryptedID>")
        } else {
            name_id
        };
        let assertion = format!(
            concat!(
                "<saml:Assertion xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" ",
                "xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" ID=\"{assertion_id}\" Version=\"2.0\" IssueInstant=\"{instant}\">",
                "<saml:Issuer>{issuer}</saml:Issuer>",
                "<saml:Subject>{name_id}",
                "<saml:SubjectConfirmation Method=\"urn:oasis:names:tc:SAML:2.0:cm:bearer\">",
                "<saml:SubjectConfirmationData NotOnOrAfter=\"{confirmation}\" Recipient=\"{recipient}\"{in_response_to}/>",
                "</saml:SubjectConfirmation></saml:Subject>",
                "<saml:Conditions NotBefore=\"{not_before}\" NotOnOrAfter=\"{not_on_or_after}\">",
                "<saml:AudienceRestriction><saml:Audience>{audience}</saml:Audience></saml:AudienceRestriction>",
                "</saml:Conditions>",
                "<saml:AuthnStatement AuthnInstant=\"{instant}\" SessionNotOnOrAfter=\"{session_until}\" SessionIndex=\"{session_index}\">",
                "<saml:AuthnContext><saml:AuthnContextClassRef>urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport</saml:AuthnContextClassRef></saml:AuthnContext>",
                "</saml:AuthnStatement>",
                "<saml:AttributeStatement>{attributes}</saml:AttributeStatement>",
                "</saml:Assertion>"
            ),
            assertion_id = self.assertion_id,
            instant = __private::time(self.issue_instant),
            issuer = self.idp_entity,
            name_id = name_id,
            confirmation = __private::time(self.confirmation_not_on_or_after),
            recipient = self.recipient,
            in_response_to = self.in_response_to_attribute(),
            not_before = __private::time(self.not_before),
            not_on_or_after = __private::time(self.not_on_or_after),
            audience = self.audience,
            session_until = __private::time(self.issue_instant + 8 * 3600),
            session_index = self.session_index,
            attributes = attributes,
        );
        if self.sign_assertion {
            __private::sign(
                &assertion,
                &self.assertion_id,
                &self.key,
                Some(&self.certificate),
                self.algorithm,
                self.digest,
            )
            .expect("the assertion is signed")
        } else {
            assertion
        }
    }

    /// The response's XML.
    pub fn xml(&self) -> String {
        let assertion = self.assertion();
        let assertion = match self.encrypt {
            Some(algorithm) => format!(
                "<saml:EncryptedAssertion>{}</saml:EncryptedAssertion>",
                __private::encrypt(&assertion, &key("sp.crt"), algorithm).expect("encrypts")
            ),
            None => assertion,
        };
        let issuer = self
            .response_issuer
            .as_ref()
            .map_or_else(String::new, |issuer| {
                format!("<saml:Issuer>{issuer}</saml:Issuer>")
            });
        let destination = self
            .destination
            .as_ref()
            .map_or_else(String::new, |destination| {
                format!(" Destination=\"{destination}\"")
            });
        let response = format!(
            concat!(
                "<samlp:Response xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ",
                "ID=\"{id}\" Version=\"2.0\" IssueInstant=\"{instant}\"{destination}{in_response_to}>",
                "{issuer}<samlp:Status><samlp:StatusCode Value=\"{status}\"/></samlp:Status>{assertion}</samlp:Response>"
            ),
            id = self.response_id,
            instant = __private::time(self.issue_instant),
            destination = destination,
            in_response_to = self.in_response_to_attribute(),
            issuer = issuer,
            status = self.status,
            assertion = assertion,
        );
        if self.sign_response {
            __private::sign(
                &response,
                &self.response_id,
                &self.key,
                Some(&self.certificate),
                self.algorithm,
                self.digest,
            )
            .expect("the response is signed")
        } else {
            response
        }
    }

    /// The response as the HTTP-POST binding carries it.
    pub fn posted(&self) -> String {
        __private::base64(self.xml().as_bytes())
    }
}

fn unique() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!("{:x}{:04}", now(), NEXT.fetch_add(1, Ordering::SeqCst))
}

/// A logout request from the identity provider, for `name_id`.
pub fn logout_request(id: &str, name_id: &str, session_index: Option<&str>) -> String {
    let now = now();
    let session_index = session_index.map_or_else(String::new, |index| {
        format!("<samlp:SessionIndex>{index}</samlp:SessionIndex>")
    });
    format!(
        concat!(
            "<samlp:LogoutRequest xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ",
            "ID=\"{id}\" Version=\"2.0\" IssueInstant=\"{instant}\" Destination=\"{destination}\" NotOnOrAfter=\"{until}\">",
            "<saml:Issuer>{issuer}</saml:Issuer>",
            "<saml:NameID Format=\"urn:oasis:names:tc:SAML:2.0:nameid-format:persistent\">{name_id}</saml:NameID>",
            "{session_index}</samlp:LogoutRequest>"
        ),
        id = id,
        instant = __private::time(now),
        destination = SLS_URL,
        until = __private::time(now + 300),
        issuer = IDP_ENTITY,
        name_id = name_id,
        session_index = session_index,
    )
}

/// The identity provider's answer to the application's logout request.
pub fn logout_response(in_response_to: &str, status: &str) -> String {
    format!(
        concat!(
            "<samlp:LogoutResponse xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ",
            "ID=\"_lr{unique}\" Version=\"2.0\" IssueInstant=\"{instant}\" Destination=\"{destination}\" InResponseTo=\"{in_response_to}\">",
            "<saml:Issuer>{issuer}</saml:Issuer>",
            "<samlp:Status><samlp:StatusCode Value=\"{status}\"/></samlp:Status></samlp:LogoutResponse>"
        ),
        unique = unique(),
        instant = __private::time(now()),
        destination = SLS_URL,
        in_response_to = in_response_to,
        issuer = IDP_ENTITY,
        status = status,
    )
}

/// The path and query of a message to the application's `sls` route with the HTTP-Redirect
/// binding, signed with the key when one is named.
pub fn to_sls(
    xml: &str,
    response: bool,
    relay_state: Option<&str>,
    signed_with: Option<&str>,
) -> String {
    let key = signed_with.map(key);
    let url = __private::redirect_url(
        SLS_URL,
        response,
        xml,
        relay_state,
        key.as_deref(),
        SignatureAlgorithm::RsaSha256,
    )
    .expect("encodes");
    url.strip_prefix(APP_URL)
        .expect("a URL of the application")
        .to_owned()
}

/// The form of a page that posts itself, as a browser submits it: its action and fields,
/// unescaped.
#[derive(Debug, Clone)]
pub struct PostedAgain {
    pub action: String,
    pub fields: Vec<(String, String)>,
}

impl PostedAgain {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Read the form of a page that posts itself (the HTTP-POST binding's page).
pub fn posted_again(page: impl AsRef<str>) -> PostedAgain {
    let page = page.as_ref();
    let start = page.find("<form ").expect("a form");
    let end = page[start..].find("</form>").expect("the form ends") + start;
    let form = &page[start..end];
    let action = attribute(&form[..form.find('>').expect("a tag")], "action").expect("an action");
    let fields = form
        .split("<input ")
        .skip(1)
        .filter_map(|input| {
            let tag = &input[..input.find('>').expect("a tag")];
            let name = attribute(tag, "name")?;
            Some((name, attribute(tag, "value").unwrap_or_default()))
        })
        .collect();
    PostedAgain { action, fields }
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let end = tag[start..].find('"')? + start;
    Some(unescape(&tag[start..end]))
}

fn unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#10;", "\n")
        .replace("&#13;", "\r")
        .replace("&#9;", "\t")
        .replace("&amp;", "&")
}
