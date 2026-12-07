//! Validation of a `samlp:Response` from the identity provider.
//!
//! The order of the checks matters: the shape of the message is checked before any signature,
//! every signature that is present must verify, and the user's data is read only from the one
//! assertion, whose position the checks fixed and whose content a verified signature covers.

use std::collections::BTreeMap;

use roxmltree::{Document, Node};

use crate::error::{Invalid, quoted};
use crate::idp::Idp;
use crate::messages::{NameId, STATUS_SUCCESS, decrypted_name_id, read_status, wrap};
use crate::xml::{self, NS_DS, NS_SAML, NS_SAMLP, children, dsig, elements, is, only_child};

const BEARER: &str = "urn:oasis:names:tc:SAML:2.0:cm:bearer";

/// What the application expects of a response.
#[derive(Debug)]
pub(crate) struct Expected<'a> {
    pub(crate) idp: &'a Idp,
    /// The IDs of the login requests this browser sent to this identity provider.
    pub(crate) request_ids: &'a [String],
    /// Now, in Unix seconds.
    pub(crate) now: i64,
}

/// An attribute of the assertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attribute {
    pub(crate) name: String,
    pub(crate) friendly_name: Option<String>,
    pub(crate) values: Vec<String>,
}

/// A response that passed every check.
#[derive(Debug, Clone)]
pub(crate) struct Validated {
    /// The Response's ID, when a verified signature covers the Response.
    pub(crate) response_id: Option<String>,
    /// The login request it answers, when it answers one.
    pub(crate) in_response_to: Option<String>,
    pub(crate) assertion_id: String,
    /// Until when the assertion could be replayed: its latest `NotOnOrAfter`, skew added.
    pub(crate) replayable_until: i64,
    pub(crate) issuer: String,
    pub(crate) name_id: Option<NameId>,
    pub(crate) session_index: Option<String>,
    pub(crate) session_not_on_or_after: Option<i64>,
    pub(crate) authn_instant: Option<i64>,
    pub(crate) authn_context: Option<String>,
    pub(crate) attributes: Vec<Attribute>,
    /// The XML of the assertion that was used, decrypted if it came encrypted.
    pub(crate) assertion_xml: String,
}

/// Validate a response's XML.
pub(crate) fn validate(xml: &str, expected: &Expected<'_>) -> Result<Validated, Invalid> {
    let idp = expected.idp;
    let config = idp.config();
    let security = &config.security;
    let skew = i64::try_from(security.allowed_clock_skew.as_secs()).unwrap_or(i64::MAX);
    let now = expected.now;

    let limits = idp.inner().limits;
    let document = xml::parse_with(xml, limits)?;
    let root = document.root_element();
    if !is(root, NS_SAMLP, "Response") {
        return Err(Invalid::new(
            "invalid_xml",
            "the message isn't a SAML Response",
        ));
    }
    if root.attribute("Version") != Some("2.0") {
        return Err(Invalid::new(
            "unsupported_version",
            "the Response isn't SAML 2.0",
        ));
    }
    let response_id = root
        .attribute("ID")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Invalid::new("missing_id", "the Response has no ID"))?
        .to_owned();
    root.attribute("IssueInstant")
        .and_then(crate::time::parse)
        .ok_or_else(|| Invalid::new("invalid_xml", "the Response has no valid IssueInstant"))?;

    let (status, reason) = read_status(root)?;
    if status != STATUS_SUCCESS {
        return Err(Invalid::new(
            "status",
            format!("the identity provider answered {reason}"),
        ));
    }

    xml::ensure_unique_ids(&document)?;

    // Exactly one assertion in the whole message, encrypted or not, as a child of the Response.
    let assertions: Vec<Node<'_, '_>> = document
        .descendants()
        .filter(|node| {
            node.is_element()
                && matches!(node.tag_name().name(), "Assertion" | "EncryptedAssertion")
        })
        .collect();
    let [assertion] = assertions.as_slice() else {
        return Err(Invalid::new(
            "wrong_number_of_assertions",
            format!(
                "the Response must hold exactly one assertion, and it holds {}",
                assertions.len()
            ),
        ));
    };
    let assertion = *assertion;
    let encrypted = is(assertion, NS_SAML, "EncryptedAssertion");
    if assertion.parent_element() != Some(root)
        || !(encrypted || is(assertion, NS_SAML, "Assertion"))
    {
        return Err(Invalid::new(
            "wrong_number_of_assertions",
            "the assertion isn't where a Response holds it",
        ));
    }

    // Signatures may only be the Response's own and the assertion's own.
    for signature in document
        .descendants()
        .filter(|node| is(*node, NS_DS, "Signature"))
    {
        let parent = signature.parent_element();
        if parent != Some(root) && (encrypted || parent != Some(assertion)) {
            return Err(Invalid::new(
                "wrong_signature",
                "the Response has a signature in an unexpected place",
            ));
        }
    }

    let response_signed = match dsig::signature_of(root)? {
        Some(signature) => {
            dsig::verify(&document, signature, idp.trust())?;
            true
        }
        None => false,
    };
    if security.want_messages_signed && !response_signed {
        return Err(Invalid::new(
            "no_signed_message",
            "the Response isn't signed, and the application requires it",
        ));
    }
    if security.want_assertions_encrypted && !encrypted {
        return Err(Invalid::new(
            "no_encrypted_assertion",
            "the assertion isn't encrypted, and the application requires it",
        ));
    }

    // When no verified signature covers the ciphertext, every refusal until the decrypted
    // assertion's own signature is verified gives the same answer. With CBC an attacker can
    // change the plaintext without the key; if "it decrypted to XML" answered differently from
    // "it didn't", they could read the assertion a byte at a time by sending changed copies. The
    // details go to the debug log.
    let opaque = |invalid: Invalid| {
        if encrypted && !response_signed {
            tracing::debug!(code = invalid.code, reason = %invalid.reason, "the decrypted assertion was refused");
            Invalid::new("decryption_failed", xml::enc::FAILED)
        } else {
            invalid
        }
    };

    // The assertion: decrypted (after the Response signature, when there is one) into its own
    // document, or the one in this document.
    let decrypted_xml;
    let decrypted;
    let (assertion_document, assertion): (&Document<'_>, Node<'_, '_>) = if encrypted {
        let key = idp.inner().sp_key.as_ref().ok_or_else(|| {
            Invalid::new(
                "decryption_failed",
                "the assertion is encrypted, and there is no SP private key",
            )
        })?;
        // CBC doesn't detect changes to the ciphertext, and how long a changed one takes to
        // refuse says something about what it decrypted to. So it is only decrypted when a
        // verified signature of the whole Response covers it, even when it is allowed.
        if xml::enc::uses_cbc(assertion) && security.allow_cbc && !response_signed {
            return Err(Invalid::new(
                "encryption_algorithm_not_allowed",
                "the assertion is encrypted with CBC, which is only decrypted from a signed Response",
            ));
        }
        let plaintext = xml::enc::decrypt(assertion, key, security.allow_cbc)?;
        decrypted_xml = wrap(assertion, &plaintext);
        decrypted = xml::parse_with(&decrypted_xml, limits)
            .map_err(|_| Invalid::new("decryption_failed", xml::enc::FAILED))?;
        let wrapper = decrypted.root_element();
        xml::only_elements(wrapper).map_err(|_| {
            opaque(Invalid::new(
                "wrong_number_of_assertions",
                "the encrypted assertion holds more than an assertion",
            ))
        })?;
        let mut inside = elements(wrapper);
        let found = inside.next().filter(|node| is(*node, NS_SAML, "Assertion"));
        if inside.next().is_some() || found.is_none() {
            return Err(opaque(Invalid::new(
                "wrong_number_of_assertions",
                "the encrypted assertion doesn't hold exactly one assertion",
            )));
        }
        let found = found.expect("checked above");
        xml::ensure_unique_ids(&decrypted).map_err(opaque)?;
        let nested = decrypted
            .descendants()
            .filter(|node| {
                node.is_element()
                    && matches!(node.tag_name().name(), "Assertion" | "EncryptedAssertion")
            })
            .count();
        if nested != 1 {
            return Err(opaque(Invalid::new(
                "wrong_number_of_assertions",
                "the encrypted assertion holds another assertion",
            )));
        }
        for signature in decrypted
            .descendants()
            .filter(|node| is(*node, NS_DS, "Signature"))
        {
            if signature.parent_element() != Some(found) {
                return Err(opaque(Invalid::new(
                    "wrong_signature",
                    "the encrypted assertion has a signature in an unexpected place",
                )));
            }
        }
        (&decrypted, found)
    } else {
        (&document, assertion)
    };

    let assertion_signed = match dsig::signature_of(assertion).map_err(opaque)? {
        Some(signature) => {
            dsig::verify(assertion_document, signature, idp.trust()).map_err(opaque)?;
            true
        }
        None => false,
    };
    if security.want_assertions_signed && !assertion_signed {
        return Err(opaque(Invalid::new(
            "no_signed_assertion",
            "the assertion isn't signed, and the application requires it",
        )));
    }
    if !response_signed && !assertion_signed {
        return Err(opaque(Invalid::new(
            "no_signature",
            "neither the Response nor its assertion is signed",
        )));
    }

    // From here on, everything read from the assertion is covered by a verified signature.
    if assertion.attribute("Version") != Some("2.0") {
        return Err(Invalid::new(
            "unsupported_version",
            "the assertion isn't SAML 2.0",
        ));
    }
    let assertion_id = assertion
        .attribute("ID")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Invalid::new("missing_id", "the assertion has no ID"))?
        .to_owned();
    assertion
        .attribute("IssueInstant")
        .and_then(crate::time::parse)
        .ok_or_else(|| Invalid::new("invalid_xml", "the assertion has no valid IssueInstant"))?;

    let entity_id = config.idp.entity_id.as_str();
    let issuer = only_child(assertion, NS_SAML, "Issuer")?
        .ok_or_else(|| Invalid::new("wrong_issuer", "the assertion has no Issuer"))?;
    let issuer = xml::text(issuer)?.trim().to_owned();
    if issuer != entity_id {
        return Err(Invalid::new(
            "wrong_issuer",
            format!(
                "the assertion comes from `{}`, not from `{entity_id}`",
                quoted(&issuer)
            ),
        ));
    }
    if let Some(response_issuer) = only_child(root, NS_SAML, "Issuer")? {
        let response_issuer = xml::text(response_issuer)?;
        if response_issuer.trim() != entity_id {
            return Err(Invalid::new(
                "wrong_issuer",
                format!(
                    "the Response comes from `{}`, not from `{entity_id}`",
                    quoted(response_issuer.trim())
                ),
            ));
        }
    }

    match root.attribute("Destination") {
        Some(destination) if destination.trim() != idp.acs_url() => {
            return Err(Invalid::new(
                "wrong_destination",
                format!(
                    "the Response was sent to `{}`, not to `{}`",
                    quoted(destination.trim()),
                    idp.acs_url()
                ),
            ));
        }
        None if response_signed => {
            return Err(Invalid::new(
                "missing_destination",
                "the signed Response has no Destination",
            ));
        }
        _ => {}
    }

    // The subject.
    let subject = only_child(assertion, NS_SAML, "Subject")?
        .ok_or_else(|| Invalid::new("invalid_xml", "the assertion has no Subject"))?;
    let plain_name_id = only_child(subject, NS_SAML, "NameID")?;
    let encrypted_name_id = only_child(subject, NS_SAML, "EncryptedID")?;
    if only_child(subject, NS_SAML, "BaseID")?.is_some() {
        return Err(Invalid::new(
            "no_nameid",
            "the subject is a BaseID, which isn't supported",
        ));
    }
    if security.want_name_id_encrypted && encrypted_name_id.is_none() {
        return Err(Invalid::new(
            "no_encrypted_nameid",
            "the NameID isn't encrypted, and the application requires it",
        ));
    }
    let name_id = match (plain_name_id, encrypted_name_id) {
        (Some(_), Some(_)) => {
            return Err(Invalid::new(
                "invalid_xml",
                "the subject has both a NameID and an EncryptedID",
            ));
        }
        (Some(name_id), None) => Some(NameId::read(name_id)?),
        (None, Some(encrypted_id)) => {
            let key = idp.inner().sp_key.as_ref().ok_or_else(|| {
                Invalid::new(
                    "decryption_failed",
                    "the NameID is encrypted, and there is no SP private key",
                )
            })?;
            let plaintext = xml::enc::decrypt(encrypted_id, key, security.allow_cbc)?;
            Some(decrypted_name_id(encrypted_id, &plaintext)?)
        }
        (None, None) => None,
    };
    match &name_id {
        None if security.want_name_id => {
            return Err(Invalid::new("no_nameid", "the assertion has no NameID"));
        }
        Some(name_id) if security.want_name_id && name_id.value.is_empty() => {
            return Err(Invalid::new(
                "empty_nameid",
                "the assertion's NameID is empty",
            ));
        }
        Some(name_id) => {
            if let Some(qualifier) = &name_id.sp_name_qualifier
                && qualifier != idp.sp_entity_id()
            {
                return Err(Invalid::new(
                    "sp_name_qualifier_mismatch",
                    format!("the NameID is qualified for `{qualifier}`, not for this application"),
                ));
            }
        }
        None => {}
    }

    // A bearer subject confirmation for this application's ACS URL that hasn't expired. The
    // Response's InResponseTo must agree with it, but only counts on its own when a verified
    // signature covers the Response: otherwise anyone could add one.
    let response_in_response_to = root
        .attribute("InResponseTo")
        .filter(|value| !value.is_empty());
    let mut confirmation = None;
    // The latest time any bearer confirmation could be used, for the replay cache.
    let mut latest_confirmation = i64::MIN;
    let mut problem = Invalid::new(
        "wrong_subject_confirmation",
        "the assertion has no bearer SubjectConfirmation",
    );
    for subject_confirmation in children(subject, NS_SAML, "SubjectConfirmation") {
        if subject_confirmation.attribute("Method") != Some(BEARER) {
            continue;
        }
        let Some(data) = only_child(subject_confirmation, NS_SAML, "SubjectConfirmationData")?
        else {
            problem = Invalid::new(
                "wrong_subject_confirmation",
                "the bearer SubjectConfirmation has no SubjectConfirmationData",
            );
            continue;
        };
        let data_in_response_to = data
            .attribute("InResponseTo")
            .filter(|value| !value.is_empty());
        if let (Some(response), Some(data)) = (response_in_response_to, data_in_response_to)
            && response != data
        {
            problem = Invalid::new(
                "wrong_in_response_to",
                format!(
                    "the SubjectConfirmationData answers `{}`, and the Response answers `{}`",
                    quoted(data),
                    quoted(response)
                ),
            );
            continue;
        }
        if let Some(not_on_or_after) = data.attribute("NotOnOrAfter").and_then(crate::time::parse) {
            latest_confirmation = latest_confirmation.max(not_on_or_after);
        }
        if confirmation.is_some() {
            continue;
        }
        match data.attribute("Recipient").map(str::trim) {
            Some(recipient) if recipient == idp.acs_url() => {}
            Some(recipient) => {
                problem = Invalid::new(
                    "wrong_recipient",
                    format!(
                        "the assertion is for `{}`, not for `{}`",
                        quoted(recipient),
                        idp.acs_url()
                    ),
                );
                continue;
            }
            None => {
                problem = Invalid::new(
                    "wrong_recipient",
                    "the SubjectConfirmationData has no Recipient",
                );
                continue;
            }
        }
        let Some(not_on_or_after) = data.attribute("NotOnOrAfter").and_then(crate::time::parse)
        else {
            problem = Invalid::new(
                "wrong_subject_confirmation",
                "the SubjectConfirmationData has no valid NotOnOrAfter",
            );
            continue;
        };
        if now >= not_on_or_after.saturating_add(skew) {
            problem = Invalid::new(
                "expired",
                "the SubjectConfirmationData has expired; check the clocks",
            );
            continue;
        }
        if let Some(not_before) = data.attribute("NotBefore") {
            match crate::time::parse(not_before) {
                Some(not_before) if not_before.saturating_sub(skew) <= now => {}
                _ => {
                    problem = Invalid::new(
                        "not_yet_valid",
                        "the SubjectConfirmationData isn't valid yet; check the clocks",
                    );
                    continue;
                }
            }
        }
        confirmation = Some((data_in_response_to, not_on_or_after));
    }
    let Some((data_in_response_to, confirmation_until)) = confirmation else {
        return Err(problem);
    };

    // The login request it answers: one this browser sent, or none when that is allowed. The
    // assertion's own InResponseTo counts, and the Response's only when it is signed.
    let signed_response_in_response_to = response_in_response_to.filter(|_| response_signed);
    let in_response_to = match data_in_response_to.or(signed_response_in_response_to) {
        Some(id) => {
            if !expected.request_ids.iter().any(|request| request == id) {
                return Err(Invalid::new(
                    "wrong_in_response_to",
                    format!(
                        "the Response answers `{}`, which isn't a login request this browser sent",
                        quoted(id)
                    ),
                ));
            }
            Some(id.to_owned())
        }
        None if security.reject_unsolicited_responses => {
            return Err(Invalid::new(
                "unsolicited",
                if response_in_response_to.is_some() {
                    "the assertion answers no login request (the InResponseTo of the unsigned Response doesn't count), and logins that start at the identity provider aren't allowed"
                } else {
                    "the Response answers no login request, and logins that start at the identity provider aren't allowed"
                },
            ));
        }
        None => None,
    };

    // Conditions: one, valid now, for this application.
    let conditions = only_child(assertion, NS_SAML, "Conditions")?
        .ok_or_else(|| Invalid::new("missing_conditions", "the assertion has no Conditions"))?;
    let mut replayable_until = confirmation_until.max(latest_confirmation);
    if let Some(not_before) = conditions.attribute("NotBefore") {
        let not_before = crate::time::parse(not_before)
            .ok_or_else(|| Invalid::new("invalid_xml", "the Conditions' NotBefore isn't a time"))?;
        if not_before.saturating_sub(skew) > now {
            return Err(Invalid::new(
                "not_yet_valid",
                "the assertion isn't valid yet; check the clocks",
            ));
        }
    }
    if let Some(not_on_or_after) = conditions.attribute("NotOnOrAfter") {
        let not_on_or_after = crate::time::parse(not_on_or_after).ok_or_else(|| {
            Invalid::new("invalid_xml", "the Conditions' NotOnOrAfter isn't a time")
        })?;
        if now >= not_on_or_after.saturating_add(skew) {
            return Err(Invalid::new(
                "expired",
                "the assertion has expired; check the clocks",
            ));
        }
        replayable_until = replayable_until.max(not_on_or_after);
    }
    xml::only_elements(conditions)?;
    let mut restrictions = 0;
    for condition in elements(conditions) {
        if is(condition, NS_SAML, "AudienceRestriction") {
            restrictions += 1;
            let audiences = children(condition, NS_SAML, "Audience")
                .map(xml::text)
                .collect::<Result<Vec<_>, _>>()?;
            if !audiences
                .iter()
                .any(|audience| audience.trim() == idp.sp_entity_id())
            {
                return Err(Invalid::new(
                    "wrong_audience",
                    format!(
                        "the assertion is for {}, not for `{}`",
                        audiences
                            .iter()
                            .map(|audience| format!("`{}`", audience.trim()))
                            .collect::<Vec<_>>()
                            .join(", "),
                        idp.sp_entity_id()
                    ),
                ));
            }
        } else if !(is(condition, NS_SAML, "OneTimeUse")
            || is(condition, NS_SAML, "ProxyRestriction"))
        {
            return Err(Invalid::new(
                "unsupported_condition",
                format!(
                    "the assertion has a <{}> condition, which isn't understood",
                    condition.tag_name().name()
                ),
            ));
        }
    }
    if restrictions == 0 {
        return Err(Invalid::new(
            "wrong_audience",
            "the assertion has no AudienceRestriction",
        ));
    }

    // One authentication statement.
    let mut statements = children(assertion, NS_SAML, "AuthnStatement");
    let statement = statements.next().ok_or_else(|| {
        Invalid::new(
            "wrong_number_of_authn_statements",
            "the assertion has no AuthnStatement",
        )
    })?;
    if statements.next().is_some() {
        return Err(Invalid::new(
            "wrong_number_of_authn_statements",
            "the assertion has more than one AuthnStatement",
        ));
    }
    let session_not_on_or_after = match statement.attribute("SessionNotOnOrAfter") {
        Some(value) => Some(
            crate::time::parse(value)
                .ok_or_else(|| Invalid::new("invalid_xml", "SessionNotOnOrAfter isn't a time"))?,
        ),
        None => None,
    };
    if let Some(until) = session_not_on_or_after
        && now >= until.saturating_add(skew)
    {
        return Err(Invalid::new(
            "session_expired",
            "the identity provider's session for this login has already expired",
        ));
    }
    let authn_context = only_child(statement, NS_SAML, "AuthnContext")?
        .map(|context| only_child(context, NS_SAML, "AuthnContextClassRef"))
        .transpose()?
        .flatten()
        .map(xml::text)
        .transpose()?
        .map(|class| class.trim().to_owned());

    // Attributes.
    let mut attributes: Vec<Attribute> = Vec::new();
    for attribute_statement in children(assertion, NS_SAML, "AttributeStatement") {
        if children(attribute_statement, NS_SAML, "EncryptedAttribute")
            .next()
            .is_some()
        {
            return Err(Invalid::new(
                "encrypted_attributes",
                "the assertion has encrypted attributes, which aren't supported",
            ));
        }
        for attribute in children(attribute_statement, NS_SAML, "Attribute") {
            let Some(name) = attribute.attribute("Name") else {
                return Err(Invalid::new("invalid_xml", "an Attribute has no Name"));
            };
            let values: Vec<String> = children(attribute, NS_SAML, "AttributeValue")
                .map(xml::string_value)
                .collect();
            if let Some(existing) = attributes.iter_mut().find(|existing| existing.name == name) {
                if !security.allow_repeat_attribute_name {
                    return Err(Invalid::new(
                        "duplicated_attribute_name",
                        format!("the attribute `{name}` is there twice"),
                    ));
                }
                existing.values.extend(values);
            } else {
                attributes.push(Attribute {
                    name: name.to_owned(),
                    friendly_name: attribute.attribute("FriendlyName").map(str::to_owned),
                    values,
                });
            }
        }
    }

    let assertion_xml = assertion_document.input_text()[assertion.range()].to_owned();

    Ok(Validated {
        response_id: response_signed.then_some(response_id),
        in_response_to,
        assertion_id,
        replayable_until: replayable_until.saturating_add(skew),
        issuer,
        name_id,
        session_index: statement.attribute("SessionIndex").map(str::to_owned),
        session_not_on_or_after,
        authn_instant: statement
            .attribute("AuthnInstant")
            .and_then(crate::time::parse),
        authn_context,
        attributes,
        assertion_xml,
    })
}

/// The attributes by name, and by friendly name.
pub(crate) fn attribute_maps(
    attributes: &[Attribute],
) -> (BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>) {
    let mut by_name = BTreeMap::new();
    let mut by_friendly_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for attribute in attributes {
        by_name.insert(attribute.name.clone(), attribute.values.clone());
        if let Some(friendly) = &attribute.friendly_name {
            by_friendly_name
                .entry(friendly.clone())
                .or_default()
                .extend(attribute.values.iter().cloned());
        }
    }
    (by_name, by_friendly_name)
}
