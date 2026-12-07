//! The user an identity provider vouched for.

use std::collections::BTreeMap;

use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// The user that came in a SAML assertion: the PHP package's `Saml2User`.
///
/// Every value here comes from an assertion whose signature was verified, except
/// `response_id`, which is there only when the response's own signature was verified, and the
/// raw XML, which is the message as it came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SamlUser {
    /// The name of the identity provider, as in `SAML2_IDPS`.
    pub idp: String,
    /// The user's NameID: their identifier at the identity provider. With a persistent or
    /// transient format it is opaque; with the email format it is an email address.
    pub name_id: String,
    /// The NameID's format, such as `urn:oasis:names:tc:SAML:2.0:nameid-format:persistent`.
    pub name_id_format: Option<String>,
    /// The NameID's `NameQualifier`.
    pub name_qualifier: Option<String>,
    /// The NameID's `SPNameQualifier`.
    pub sp_name_qualifier: Option<String>,
    /// The identity provider's session, which single logout names.
    pub session_index: Option<String>,
    /// When the identity provider wants the application's session to end, if it says.
    pub session_not_on_or_after: Option<Timestamp>,
    /// When the user authenticated at the identity provider.
    pub authn_instant: Option<Timestamp>,
    /// How the user authenticated, such as
    /// `urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport`.
    pub authn_context: Option<String>,
    /// The attributes by name, each with all its values, in order.
    pub attributes: BTreeMap<String, Vec<String>>,
    /// The attributes by friendly name, for those that have one.
    pub friendly_attributes: BTreeMap<String, Vec<String>>,
    /// The identity provider's entity ID.
    pub issuer: String,
    /// The response's ID, when the identity provider signed the response itself. When only the
    /// assertion is signed, nothing vouches for the response's ID, so it isn't given.
    pub response_id: Option<String>,
    /// The assertion's ID.
    pub assertion_id: String,
    /// The assertion's XML (decrypted, if it came encrypted), when `SAML2_RAW_ASSERTION` is
    /// on. A signature covers it, except its comments, which signatures never cover: read
    /// values from the fields above, not from this XML.
    pub raw_assertion: Option<String>,
    /// The response's XML as the identity provider sent it, when `SAML2_RAW_ASSERTION` is on.
    /// When only the assertion is signed, nothing vouches for the rest of it; keep it for logs
    /// and audits.
    pub raw_response: Option<String>,
}

impl SamlUser {
    /// The user's NameID, as PHP's `getUserId()` returns it.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.name_id
    }

    /// Every value of the attribute with this name.
    #[must_use]
    pub fn attribute(&self, name: &str) -> Option<&[String]> {
        self.attributes.get(name).map(Vec::as_slice)
    }

    /// The first value of the attribute with this name.
    #[must_use]
    pub fn first(&self, name: &str) -> Option<&str> {
        self.attributes
            .get(name)
            .and_then(|values| values.first())
            .map(String::as_str)
    }

    /// Every value of the attributes with this friendly name.
    #[must_use]
    pub fn attribute_with_friendly_name(&self, friendly_name: &str) -> Option<&[String]> {
        self.friendly_attributes
            .get(friendly_name)
            .map(Vec::as_slice)
    }

    /// A user for tests, made without a response: see [`fake`](crate::fake()).
    pub fn fake(name_id: impl Into<String>) -> FakeUser {
        FakeUser(Self {
            idp: String::new(),
            name_id: name_id.into(),
            name_id_format: Some(crate::config::NAMEID_PERSISTENT.to_owned()),
            name_qualifier: None,
            sp_name_qualifier: None,
            session_index: Some("_fake-session".to_owned()),
            session_not_on_or_after: None,
            authn_instant: None,
            authn_context: Some(crate::config::AC_PASSWORD_PROTECTED_TRANSPORT.to_owned()),
            attributes: BTreeMap::new(),
            friendly_attributes: BTreeMap::new(),
            issuer: "https://idp.test".to_owned(),
            response_id: Some("_fake-response".to_owned()),
            assertion_id: "_fake-assertion".to_owned(),
            raw_assertion: None,
            raw_response: None,
        })
    }
}

/// A [`SamlUser`] for tests, built with [`SamlUser::fake`].
#[derive(Debug, Clone)]
#[must_use]
pub struct FakeUser(pub(crate) SamlUser);

impl FakeUser {
    /// Give it an attribute with these values.
    pub fn attribute<I, V>(mut self, name: impl Into<String>, values: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<String>,
    {
        self.0
            .attributes
            .insert(name.into(), values.into_iter().map(Into::into).collect());
        self
    }

    /// Give it an attribute with these values and a friendly name.
    pub fn friendly_attribute<I, V>(
        mut self,
        name: impl Into<String>,
        friendly_name: impl Into<String>,
        values: I,
    ) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<String>,
    {
        let values: Vec<String> = values.into_iter().map(Into::into).collect();
        self.0
            .friendly_attributes
            .insert(friendly_name.into(), values.clone());
        self.0.attributes.insert(name.into(), values);
        self
    }

    /// Set the NameID's format.
    pub fn name_id_format(mut self, format: impl Into<String>) -> Self {
        self.0.name_id_format = Some(format.into());
        self
    }

    /// Set the identity provider's session index.
    pub fn session_index(mut self, session_index: impl Into<String>) -> Self {
        self.0.session_index = Some(session_index.into());
        self
    }
}

impl From<FakeUser> for SamlUser {
    fn from(user: FakeUser) -> Self {
        user.0
    }
}
