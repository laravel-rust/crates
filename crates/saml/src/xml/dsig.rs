//! XML signatures as SAML uses them: one enveloped signature on the element that is its
//! parent, over that element, with exclusive or inclusive canonicalization.
//!
//! Verification refuses everything else before any cryptography runs: a signature with more
//! than one reference, a reference to another element, transforms other than
//! enveloped-signature and canonicalization, `Object` elements, unknown children, and
//! algorithms that aren't allowed. The caller reads only the element the signature covers.

use roxmltree::{Document, Node};

use super::c14n::{self, Method};
use super::{MAX_NAMESPACES_IN_SCOPE, NS_DS, NS_EXC_C14N, count_ids, elements, is, only_elements};
use crate::crypto::{
    Certificate, DigestAlgorithm, PrivateKey, SignatureAlgorithm, base64_decode, base64_encode,
    constant_time_eq,
};
use crate::error::Invalid;

const ENVELOPED: &str = "http://www.w3.org/2000/09/xmldsig#enveloped-signature";

/// The keys a signature may be made with: certificates, or fingerprints of the certificate
/// that the signature carries in its `KeyInfo`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Trust<'a> {
    pub(crate) certificates: &'a [Certificate],
    pub(crate) fingerprints: &'a [(DigestAlgorithm, Vec<u8>)],
    pub(crate) allow_sha1: bool,
}

/// What a verified signature used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Verified {
    pub(crate) signature: SignatureAlgorithm,
    pub(crate) digest: DigestAlgorithm,
}

/// Find the `ds:Signature` children of an element. More than one is refused.
pub(crate) fn signature_of<'a, 'input>(
    element: Node<'a, 'input>,
) -> Result<Option<Node<'a, 'input>>, Invalid> {
    let mut signatures = elements(element).filter(|child| is(*child, NS_DS, "Signature"));
    let first = signatures.next();
    if signatures.next().is_some() {
        return Err(Invalid::new(
            "wrong_signature",
            format!(
                "<{}> has more than one signature",
                element.tag_name().name()
            ),
        ));
    }
    Ok(first)
}

/// Verify the enveloped `signature`, which must be a child of the element it signs.
pub(crate) fn verify(
    document: &Document<'_>,
    signature: Node<'_, '_>,
    trust: Trust<'_>,
) -> Result<Verified, Invalid> {
    let wrong = |reason: &str| Invalid::new("wrong_signature", reason.to_owned());
    let Some(signed) = signature.parent_element() else {
        return Err(wrong("the signature has no parent element"));
    };

    // <Signature>: SignedInfo, SignatureValue, KeyInfo?, and nothing else.
    only_elements(signature)?;
    let children: Vec<_> = elements(signature).collect();
    let (signed_info, signature_value, key_info) = match children.as_slice() {
        [info, value] => (*info, *value, None),
        [info, value, key] => (*info, *value, Some(*key)),
        _ => {
            return Err(wrong(
                "the signature must hold SignedInfo, SignatureValue and at most a KeyInfo",
            ));
        }
    };
    if !is(signed_info, NS_DS, "SignedInfo")
        || !is(signature_value, NS_DS, "SignatureValue")
        || key_info.is_some_and(|key| !is(key, NS_DS, "KeyInfo"))
    {
        return Err(wrong(
            "the signature's children aren't SignedInfo, SignatureValue and KeyInfo",
        ));
    }

    // <SignedInfo>: CanonicalizationMethod, SignatureMethod, one Reference.
    only_elements(signed_info)?;
    let info: Vec<_> = elements(signed_info).collect();
    let [canonicalization, method, reference] = info.as_slice() else {
        return Err(wrong(
            "SignedInfo must hold a CanonicalizationMethod, a SignatureMethod and exactly one Reference",
        ));
    };
    if !is(*canonicalization, NS_DS, "CanonicalizationMethod")
        || !is(*method, NS_DS, "SignatureMethod")
        || !is(*reference, NS_DS, "Reference")
    {
        return Err(wrong(
            "SignedInfo must hold a CanonicalizationMethod, a SignatureMethod and exactly one Reference",
        ));
    }

    let signed_info_method = c14n_method(*canonicalization)?;

    let algorithm = method
        .attribute("Algorithm")
        .and_then(SignatureAlgorithm::from_uri)
        .ok_or_else(|| {
            Invalid::new(
                "unsupported_algorithm",
                "the signature algorithm isn't supported",
            )
        })?;
    if elements(*method).next().is_some() {
        return Err(wrong(
            "SignatureMethod has parameters, which aren't supported",
        ));
    }
    if algorithm.is_sha1() && !trust.allow_sha1 {
        return Err(Invalid::new(
            "sha1_refused",
            "the message is signed with SHA-1, which isn't allowed",
        ));
    }

    // <Reference URI="#id">: Transforms?, DigestMethod, DigestValue.
    only_elements(*reference)?;
    let uri = reference
        .attribute("URI")
        .ok_or_else(|| wrong("the signature's Reference has no URI"))?;
    match uri.strip_prefix('#') {
        Some(id) if !id.is_empty() => {
            if signed.attribute("ID") != Some(id) {
                return Err(Invalid::new(
                    "wrong_signature",
                    "the signature doesn't sign the element it is in",
                ));
            }
            if count_ids(document, id) != 1 {
                return Err(Invalid::new(
                    "duplicate_id",
                    format!("the ID `{id}` that the signature references isn't unique"),
                ));
            }
        }
        None if uri.is_empty() => {
            if signed != document.root_element() {
                return Err(Invalid::new(
                    "wrong_signature",
                    "a signature of the whole document must be in its root element",
                ));
            }
        }
        _ => {
            return Err(wrong(
                "the signature's Reference URI isn't a reference to an element of the message",
            ));
        }
    }

    let parts: Vec<_> = elements(*reference).collect();
    let (transforms, digest_method, digest_value) = match parts.as_slice() {
        [transforms, method, value] if is(*transforms, NS_DS, "Transforms") => {
            (Some(*transforms), *method, *value)
        }
        [method, value] => (None, *method, *value),
        _ => {
            return Err(wrong(
                "the Reference must hold Transforms, DigestMethod and DigestValue",
            ));
        }
    };
    if !is(digest_method, NS_DS, "DigestMethod") || !is(digest_value, NS_DS, "DigestValue") {
        return Err(wrong(
            "the Reference must hold Transforms, DigestMethod and DigestValue",
        ));
    }

    // Transforms: enveloped-signature, then at most one canonicalization.
    let mut enveloped = false;
    let mut reference_method = None;
    if let Some(transforms) = transforms {
        only_elements(transforms)?;
        for transform in elements(transforms) {
            if !is(transform, NS_DS, "Transform") {
                return Err(wrong("Transforms holds something other than a Transform"));
            }
            let algorithm = transform.attribute("Algorithm").unwrap_or_default();
            if algorithm == ENVELOPED && !enveloped && reference_method.is_none() {
                if elements(transform).next().is_some() {
                    return Err(wrong("the enveloped-signature transform has parameters"));
                }
                enveloped = true;
            } else if reference_method.is_none()
                && enveloped
                && Method::from_uri(algorithm).is_some()
            {
                reference_method = Some(c14n_method(transform)?);
            } else {
                return Err(Invalid::new(
                    "unsupported_algorithm",
                    format!(
                        "the signature uses the transform `{algorithm}`, which isn't supported here"
                    ),
                ));
            }
        }
    }
    if !enveloped {
        return Err(wrong("the signature has no enveloped-signature transform"));
    }
    // Without a canonicalization transform, the node-set becomes octets with Canonical XML 1.0.
    let mut reference_method = reference_method
        .unwrap_or_else(|| Method::from_uri(c14n::INCLUSIVE).expect("a known method"));
    // A same-document reference (`#id` or ``) leaves comments out, whatever the method says.
    reference_method.comments = false;

    let digest = digest_method
        .attribute("Algorithm")
        .and_then(DigestAlgorithm::from_uri)
        .ok_or_else(|| {
            Invalid::new(
                "unsupported_algorithm",
                "the digest algorithm isn't supported",
            )
        })?;
    if elements(digest_method).next().is_some() {
        return Err(wrong("DigestMethod has parameters, which aren't supported"));
    }
    if digest.is_sha1() && !trust.allow_sha1 {
        return Err(Invalid::new(
            "sha1_refused",
            "the message's signature uses a SHA-1 digest, which isn't allowed",
        ));
    }

    let expected = super::text(digest_value)
        .ok()
        .and_then(|value| base64_decode(&value))
        .filter(|value| value.len() == digest.len())
        .ok_or_else(|| wrong("the DigestValue isn't a digest"))?;
    let signature_bytes = super::text(signature_value)
        .ok()
        .and_then(|value| base64_decode(&value))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| wrong("the SignatureValue isn't base64"))?;

    // The certificates to try: the trusted ones, or the KeyInfo's when a fingerprint matches.
    let carried;
    let certificates: &[Certificate] = if trust.certificates.is_empty() {
        carried = carried_certificates(key_info, trust)?;
        &carried
    } else {
        trust.certificates
    };
    if certificates.is_empty() {
        return Err(Invalid::new(
            "invalid_signature",
            "the certificate in the signature doesn't match the identity provider's fingerprint",
        ));
    }

    // The canonical forms may be no larger than four times the message and 64 KiB: see the c14n
    // module for the shape that would make them thousands of times larger.
    let limit = c14n::limit_for(document);
    let too_large = |element: Node<'_, '_>, too_large: c14n::TooLarge| {
        Invalid::new(
            "invalid_signature",
            format!(
                "the canonical form of the signed <{}> would be longer than {} KiB, four times the message's size and 64 KiB, which signed messages stay under",
                element.tag_name().name(),
                too_large.limit / 1024
            ),
        )
    };

    // The signature over SignedInfo first: it is small, so a message nobody signed is refused
    // before the signed element, which may be large, is canonicalized.
    let canonical_info = c14n::canonicalize_within(signed_info, None, &signed_info_method, limit)
        .map_err(|error| too_large(signed_info, error))?;
    if !certificates
        .iter()
        .any(|certificate| certificate.verify(algorithm, &canonical_info, &signature_bytes))
    {
        return Err(Invalid::new(
            "invalid_signature",
            format!(
                "the signature of <{}> isn't valid for the identity provider's certificate",
                signed.tag_name().name()
            ),
        ));
    }

    // Then the digest of the signed element, without this signature. A genuine signature
    // copied from another message gets here with whatever element now has its ID, so the
    // canonical form is fed to the digest as it is written, and stops at the limit.
    let target = if uri.is_empty() {
        document.root()
    } else {
        signed
    };
    let actual = c14n::digest(
        target,
        Some(signature.id()),
        &reference_method,
        digest,
        limit,
    )
    .map_err(|error| too_large(signed, error))?;
    if !constant_time_eq(&actual, &expected) {
        return Err(Invalid::new(
            "invalid_signature",
            format!(
                "the digest of the signed <{}> doesn't match: it was changed after it was signed",
                signed.tag_name().name()
            ),
        ));
    }

    Ok(Verified {
        signature: algorithm,
        digest,
    })
}

/// The canonicalization method of a `CanonicalizationMethod` or `Transform` element.
fn c14n_method(element: Node<'_, '_>) -> Result<Method, Invalid> {
    let algorithm = element.attribute("Algorithm").unwrap_or_default();
    let mut method = Method::from_uri(algorithm).ok_or_else(|| {
        Invalid::new(
            "unsupported_algorithm",
            format!("the canonicalization `{algorithm}` isn't supported"),
        )
    })?;

    only_elements(element)?;
    let parameters: Vec<_> = elements(element).collect();
    match parameters.as_slice() {
        [] => {}
        [inclusive] if method.exclusive && is(*inclusive, NS_EXC_C14N, "InclusiveNamespaces") => {
            method = method.with_prefix_list(inclusive.attribute("PrefixList").unwrap_or_default());
            // Each element looks at every prefix listed; no more can be in scope than this.
            if method.inclusive_prefixes.len() > MAX_NAMESPACES_IN_SCOPE + 1 {
                return Err(Invalid::new(
                    "wrong_signature",
                    format!(
                        "the canonicalization's PrefixList names more than {} prefixes",
                        MAX_NAMESPACES_IN_SCOPE + 1
                    ),
                ));
            }
        }
        _ => {
            return Err(Invalid::new(
                "wrong_signature",
                "the canonicalization has parameters that aren't supported",
            ));
        }
    }
    Ok(method)
}

/// The certificates of a `KeyInfo` whose fingerprints are trusted.
fn carried_certificates(
    key_info: Option<Node<'_, '_>>,
    trust: Trust<'_>,
) -> Result<Vec<Certificate>, Invalid> {
    let Some(key_info) = key_info else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for data in elements(key_info).filter(|node| is(*node, NS_DS, "X509Data")) {
        for certificate in elements(data).filter(|node| is(*node, NS_DS, "X509Certificate")) {
            let Some(der) = super::text(certificate)
                .ok()
                .and_then(|text| base64_decode(&text))
            else {
                continue;
            };
            let trusted = trust.fingerprints.iter().any(|(algorithm, fingerprint)| {
                (!algorithm.is_sha1() || trust.allow_sha1)
                    && constant_time_eq(&algorithm.digest(&der), fingerprint)
            });
            if trusted && let Ok(certificate) = Certificate::from_der(&der) {
                found.push(certificate);
            }
        }
    }
    Ok(found)
}

/// Sign the element with this `ID` in `xml` with an enveloped signature, put after its
/// `Issuer` child (or first), as SAML's schema wants it. Returns the signed document.
pub(crate) fn sign(
    xml: &str,
    id: &str,
    key: &PrivateKey,
    certificate: Option<&Certificate>,
    algorithm: SignatureAlgorithm,
    digest: DigestAlgorithm,
) -> Result<String, String> {
    const PLACEHOLDER: &str = "laravel-saml-signature-value";

    let document =
        super::parse_with(xml, super::Limits::LOCAL).map_err(|invalid| invalid.reason)?;
    let element = document
        .descendants()
        .find(|node| node.is_element() && node.attribute("ID") == Some(id))
        .ok_or_else(|| format!("no element has the ID `{id}`"))?;

    let digest_value =
        base64_encode(&digest.digest(&c14n::canonicalize(element, None, &Method::exclusive())));
    let key_info = certificate.map_or_else(String::new, |certificate| {
        format!(
            "<ds:KeyInfo><ds:X509Data><ds:X509Certificate>{}</ds:X509Certificate></ds:X509Data></ds:KeyInfo>",
            certificate.base64()
        )
    });
    let signature = format!(
        concat!(
            "<ds:Signature xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\">",
            "<ds:SignedInfo>",
            "<ds:CanonicalizationMethod Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"/>",
            "<ds:SignatureMethod Algorithm=\"{algorithm}\"/>",
            "<ds:Reference URI=\"#{id}\">",
            "<ds:Transforms>",
            "<ds:Transform Algorithm=\"http://www.w3.org/2000/09/xmldsig#enveloped-signature\"/>",
            "<ds:Transform Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"/>",
            "</ds:Transforms>",
            "<ds:DigestMethod Algorithm=\"{digest}\"/>",
            "<ds:DigestValue>{digest_value}</ds:DigestValue>",
            "</ds:Reference>",
            "</ds:SignedInfo>",
            "<ds:SignatureValue>{placeholder}</ds:SignatureValue>",
            "{key_info}",
            "</ds:Signature>"
        ),
        algorithm = algorithm.uri(),
        id = super::escape_attribute(id),
        digest = digest.uri(),
        digest_value = digest_value,
        placeholder = PLACEHOLDER,
        key_info = key_info,
    );

    // Right after the Issuer child, or as the first child.
    let issuer = elements(element)
        .next()
        .filter(|child| child.tag_name().name() == "Issuer");
    let at = match issuer {
        Some(issuer) => issuer.range().end,
        None => super::start_tag_end(element),
    };
    let mut signed = String::with_capacity(xml.len() + signature.len() + 512);
    signed.push_str(&xml[..at]);
    signed.push_str(&signature);
    signed.push_str(&xml[at..]);
    let placeholder = at
        + signature
            .find(PLACEHOLDER)
            .expect("the signature holds the placeholder");

    // Sign the canonical SignedInfo as it sits in the document.
    let value = {
        let document =
            super::parse_with(&signed, super::Limits::LOCAL).map_err(|invalid| invalid.reason)?;
        let signed_info = document
            .descendants()
            .find(|node| {
                is(*node, NS_DS, "SignedInfo")
                    && node
                        .parent()
                        .and_then(|parent| parent.parent_element())
                        .and_then(|parent| parent.attribute("ID"))
                        == Some(id)
            })
            .ok_or("the signature wasn't inserted")?;
        let canonical = c14n::canonicalize(signed_info, None, &Method::exclusive());
        base64_encode(&key.sign(algorithm, &canonical)?)
    };

    signed.replace_range(placeholder..placeholder + PLACEHOLDER.len(), &value);
    Ok(signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    fn read(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/keys/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn certificate(name: &str) -> Certificate {
        Certificate::parse_all(&read(name)).unwrap().remove(0)
    }

    const MESSAGE: &str = concat!(
        "<samlp:LogoutRequest xmlns:samlp=\"urn:oasis:names:tc:SAML:2.0:protocol\" ",
        "xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\" ID=\"_m1\" Version=\"2.0\" ",
        "IssueInstant=\"2026-12-07T10:00:00Z\"><saml:Issuer>https://idp.test</saml:Issuer>",
        "<saml:NameID>laravel-saml-signature-value</saml:NameID></samlp:LogoutRequest>"
    );

    fn check(
        xml: &str,
        certificates: &[Certificate],
        allow_sha1: bool,
    ) -> Result<Verified, Invalid> {
        let document = parse(xml).unwrap();
        let signature = signature_of(document.root_element())
            .unwrap()
            .expect("signed");
        let trust = Trust {
            certificates,
            fingerprints: &[],
            allow_sha1,
        };
        verify(&document, signature, trust)
    }

    #[test]
    fn signatures_made_here_verify() {
        let key = PrivateKey::parse(&read("idp.key")).unwrap();
        let certificate = certificate("idp.crt");
        for (algorithm, digest) in [
            (SignatureAlgorithm::RsaSha256, DigestAlgorithm::Sha256),
            (SignatureAlgorithm::RsaSha384, DigestAlgorithm::Sha384),
            (SignatureAlgorithm::RsaSha512, DigestAlgorithm::Sha512),
        ] {
            let signed = sign(MESSAGE, "_m1", &key, Some(&certificate), algorithm, digest).unwrap();
            assert!(
                signed.contains("</saml:Issuer><ds:Signature "),
                "after the Issuer"
            );
            // The NameID that looks like the placeholder is left alone.
            assert!(signed.contains("<saml:NameID>laravel-saml-signature-value</saml:NameID>"));
            let verified = check(&signed, std::slice::from_ref(&certificate), false).unwrap();
            assert_eq!(
                verified,
                Verified {
                    signature: algorithm,
                    digest
                }
            );
        }
    }

    #[test]
    fn a_change_or_another_key_fails() {
        let key = PrivateKey::parse(&read("idp.key")).unwrap();
        let signed = sign(
            MESSAGE,
            "_m1",
            &key,
            None,
            SignatureAlgorithm::RsaSha256,
            DigestAlgorithm::Sha256,
        )
        .unwrap();
        let idp = [certificate("idp.crt")];
        check(&signed, &idp, false).unwrap();

        let changed = signed.replacen("https://idp.test", "https://idp.tesT", 1);
        assert_eq!(
            check(&changed, &idp, false).unwrap_err().code,
            "invalid_signature"
        );
        assert_eq!(
            check(&signed, &[certificate("attacker.crt")], false)
                .unwrap_err()
                .code,
            "invalid_signature"
        );
        // The old and the new certificate of a rollover.
        check(
            &signed,
            &[certificate("idp-next.crt"), certificate("idp.crt")],
            false,
        )
        .unwrap();

        let attacker = PrivateKey::parse(&read("attacker.key")).unwrap();
        let forged = sign(
            MESSAGE,
            "_m1",
            &attacker,
            Some(&idp[0]),
            SignatureAlgorithm::RsaSha256,
            DigestAlgorithm::Sha256,
        )
        .unwrap();
        assert_eq!(
            check(&forged, &idp, false).unwrap_err().code,
            "invalid_signature"
        );
    }

    #[test]
    fn sha1_needs_allowing() {
        let key = PrivateKey::parse(&read("idp.key")).unwrap();
        let idp = [certificate("idp.crt")];
        for (algorithm, digest) in [
            (SignatureAlgorithm::RsaSha1, DigestAlgorithm::Sha256),
            (SignatureAlgorithm::RsaSha256, DigestAlgorithm::Sha1),
        ] {
            let signed = sign(MESSAGE, "_m1", &key, None, algorithm, digest).unwrap();
            assert_eq!(
                check(&signed, &idp, false).unwrap_err().code,
                "sha1_refused"
            );
            check(&signed, &idp, true).unwrap();
        }
    }
}
