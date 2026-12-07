//! Attacks on real messages, captured from SimpleSAMLphp 2.5.5 (xmlseclibs) and pysaml2 7.5.5
//! (xmlsec1) running locally, kept in `tests/fixtures/`.
//!
//! Every test starts from a message that passes every check, changes one thing, and checks the
//! answer: the attack must fail, and fail for the reason expected.

use std::ops::Range;

use base64::Engine as _;
use laravel_saml::__check::{self, Accepted};
use laravel_saml::__private;
use laravel_saml::{DigestAlgorithm, EncryptionAlgorithm, IdpConfig, SignatureAlgorithm};
use roxmltree::{Document, Node};
use sha2::Digest as _;

const SSP_ENTITY: &str = "http://127.0.0.1:8899/simplesaml/idp";
const PY_ENTITY: &str = "http://127.0.0.1:8898/idp";
const APP: &str = "http://localhost:8893";
const DS: &str = "http://www.w3.org/2000/09/xmldsig#";
const SAML: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
const XENC: &str = "http://www.w3.org/2001/04/xmlenc#";

type Checked = Result<Accepted, (&'static str, String)>;

fn read(path: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{path}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("the fixture exists")
}

fn manifest(dir: &str) -> serde_json::Value {
    serde_json::from_str(&read(&format!("{dir}/manifest.json"))).expect("the manifest is JSON")
}

/// A captured response, the identity provider name it was sent to, the request it answers, and
/// a time when it is valid.
struct Fixture {
    dir: &'static str,
    idp: &'static str,
    xml: String,
    request: Option<String>,
    now: i64,
}

fn load(dir: &'static str, name: &'static str) -> Fixture {
    let manifest = manifest(dir);
    let entry = &manifest[name];
    Fixture {
        dir,
        idp: name.trim_end_matches("-unsolicited"),
        xml: read(&format!("{dir}/{name}.xml")),
        request: entry["request_id"].as_str().map(str::to_owned),
        now: __check::time(entry["issue_instant"].as_str().expect("an issue instant")) + 5,
    }
}

/// The settings the application had when the fixtures were captured.
fn settings(dir: &str) -> IdpConfig {
    let mut config = IdpConfig::default();
    if dir == "ssp" {
        config.idp.entity_id = SSP_ENTITY.to_owned();
        config.idp.sso_url =
            "http://127.0.0.1:8899/simplesaml/module.php/saml/idp/singleSignOnService".to_owned();
        config.idp.slo_url =
            Some("http://127.0.0.1:8899/simplesaml/module.php/saml/idp/singleLogout".to_owned());
        config.idp.x509_certs = vec![read("keys/idp.crt")];
    } else {
        config.idp.entity_id = PY_ENTITY.to_owned();
        config.idp.sso_url = "http://127.0.0.1:8898/sso/redirect".to_owned();
        config.idp.slo_url = Some("http://127.0.0.1:8898/slo/redirect".to_owned());
        config.idp.x509_certs = vec![read("keys/idp-next.crt")];
    }
    config.sp.x509_cert = Some(read("keys/sp.crt"));
    config.sp.private_key = Some(read("keys/sp.key"));
    config
}

fn settings_with(dir: &str, change: impl FnOnce(&mut IdpConfig)) -> IdpConfig {
    let mut config = settings(dir);
    change(&mut config);
    config
}

impl Fixture {
    fn check_at(&self, xml: &str, config: &IdpConfig, now: i64) -> Checked {
        let requests: Vec<&str> = self.request.as_deref().into_iter().collect();
        __check::response(self.idp, config, APP, xml, &requests, now)
    }

    fn check_with(&self, xml: &str, config: &IdpConfig) -> Checked {
        self.check_at(xml, config, self.now)
    }

    fn check(&self, xml: &str) -> Checked {
        self.check_with(xml, &settings(self.dir))
    }
}

/// The identity provider's key and certificate, to sign changed messages as it would.
fn idp_key(dir: &str) -> (String, String) {
    if dir == "ssp" {
        (read("keys/idp.key"), read("keys/idp.crt"))
    } else {
        (read("keys/idp-next.key"), read("keys/idp-next.crt"))
    }
}

#[track_caller]
fn refused(result: Checked, codes: &[&str]) {
    match result {
        Ok(accepted) => panic!("the message was accepted, as `{}`", accepted.name_id),
        Err((code, reason)) => assert!(
            codes.contains(&code),
            "refused as `{code}` ({reason}), expected one of {codes:?}"
        ),
    }
}

// --- Cutting real XML, with roxmltree's positions --------------------------------------------

fn parse(xml: &str) -> Document<'_> {
    Document::parse(xml).expect("the XML parses")
}

fn is(node: Node<'_, '_>, namespace: &str, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node.tag_name().namespace() == Some(namespace)
}

fn is_root(node: Node<'_, '_>) -> bool {
    node.parent().is_some_and(|parent| parent.is_root())
}

/// The range of the first element matching.
fn find(xml: &str, matches: impl Fn(Node<'_, '_>) -> bool) -> Option<Range<usize>> {
    parse(xml)
        .descendants()
        .find(|node| matches(*node))
        .map(|node| node.range())
}

/// The range of the `ds:Signature` that is a direct child of the first `{namespace}name`.
fn signature_in(xml: &str, namespace: &str, name: &str) -> Option<Range<usize>> {
    find(xml, |node| {
        is(node, DS, "Signature")
            && node
                .parent_element()
                .is_some_and(|parent| is(parent, namespace, name))
    })
}

fn assertion(xml: &str) -> Range<usize> {
    find(xml, |node| is(node, SAML, "Assertion")).expect("the message has an assertion")
}

fn root_signature(xml: &str) -> Option<Range<usize>> {
    find(xml, |node| {
        is(node, DS, "Signature") && node.parent_element().is_some_and(is_root)
    })
}

fn response_issuer(xml: &str) -> Range<usize> {
    find(xml, |node| {
        is(node, SAML, "Issuer") && node.parent_element().is_some_and(is_root)
    })
    .expect("an issuer")
}

/// The range of the text of the first element matching.
fn text_of(xml: &str, matches: impl Fn(Node<'_, '_>) -> bool) -> Range<usize> {
    let document = parse(xml);
    let node = document
        .descendants()
        .find(|node| matches(*node))
        .expect("the element exists");
    node.first_child().expect("the element has text").range()
}

fn replace(xml: &str, range: Range<usize>, with: &str) -> String {
    format!("{}{}{}", &xml[..range.start], with, &xml[range.end..])
}

fn insert(xml: &str, at: usize, what: &str) -> String {
    format!("{}{what}{}", &xml[..at], &xml[at..])
}

fn remove(xml: &str, range: Range<usize>) -> String {
    replace(xml, range, "")
}

/// Replace the first `from` with `to`, which must be there.
#[track_caller]
fn swap(xml: &str, from: &str, to: &str) -> String {
    assert!(xml.contains(from), "`{from}` isn't in the message");
    xml.replacen(from, to, 1)
}

/// The ID of the first element matching.
fn id_of(xml: &str, matches: impl Fn(Node<'_, '_>) -> bool) -> String {
    parse(xml)
        .descendants()
        .find(|node| matches(*node))
        .and_then(|node| node.attribute("ID"))
        .expect("the element has an ID")
        .to_owned()
}

/// Where the start tag of the element at `range` ends.
fn after_start_tag(xml: &str, range: &Range<usize>) -> usize {
    range.start + xml[range.start..].find('>').expect("the start tag ends") + 1
}

/// Where the end tag of the element at `range` starts.
fn before_end_tag(xml: &str, range: &Range<usize>) -> usize {
    range.start
        + xml[range.clone()]
            .rfind("</")
            .expect("the element has an end tag")
}

/// The prefix of the root element, such as `samlp` or `ns0`.
fn root_prefix(xml: &str) -> String {
    let document = parse(xml);
    let start = document.root_element().range().start + 1;
    let name = &xml[start..];
    name[..name.find(':').expect("the root is prefixed")].to_owned()
}

/// The assertion with its own signature taken out.
fn unsigned_assertion(xml: &str) -> String {
    let range = assertion(xml);
    let text = &xml[range.clone()];
    match signature_in(xml, SAML, "Assertion") {
        Some(signature) => remove(
            text,
            signature.start - range.start..signature.end - range.start,
        ),
        None => text.to_owned(),
    }
}

/// The assertion for `admin@evil.example` instead of `name_id`, with this ID.
fn evil(assertion: &str, name_id: &str, original_id: &str, id: &str) -> String {
    let changed = swap(assertion, &format!(">{name_id}<"), ">admin@evil.example<");
    swap(
        &changed,
        &format!("ID=\"{original_id}\""),
        &format!("ID=\"{id}\""),
    )
}

/// Take out the element's own signature and sign it again with the identity provider's key.
fn resign(dir: &str, xml: &str, id: &str) -> String {
    let document = parse(xml);
    let element = document
        .descendants()
        .find(|node| node.attribute("ID") == Some(id))
        .expect("the element exists");
    let unsigned = match element.children().find(|child| is(*child, DS, "Signature")) {
        Some(signature) => remove(xml, signature.range()),
        None => xml.to_owned(),
    };
    let (key, certificate) = idp_key(dir);
    __private::sign(
        &unsigned,
        id,
        &key,
        Some(&certificate),
        SignatureAlgorithm::RsaSha256,
        DigestAlgorithm::Sha256,
    )
    .expect("signs")
}

fn without_root_signature(xml: &str) -> String {
    match root_signature(xml) {
        Some(signature) => remove(xml, signature),
        None => xml.to_owned(),
    }
}

// --- The captured messages pass ---------------------------------------------------------------

#[test]
fn the_captured_responses_pass_every_check() {
    for (dir, name) in [
        ("ssp", "ssp-both"),
        ("ssp", "ssp-assertion"),
        ("ssp", "ssp-encrypted"),
        ("ssp", "ssp-cbc"),
        ("pysaml", "fx-py-both"),
        ("pysaml", "fx-py-3des"),
        ("pysaml", "fx-py-gcm"),
    ] {
        let fixture = load(dir, name);
        let accepted = fixture
            .check(&fixture.xml)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(!accepted.name_id.is_empty(), "{name}");
        assert_eq!(accepted.in_response_to, fixture.request, "{name}");
        assert!(accepted.session_index.is_some(), "{name}");
        if dir == "ssp" {
            assert_eq!(accepted.attributes["mail"], ["jdoe@example.test"], "{name}");
            assert_eq!(
                accepted.attributes["eduPersonAffiliation"],
                ["member", "staff"],
                "{name}"
            );
        } else {
            assert_eq!(accepted.name_id, format!("alice-at-{name}"), "{name}");
            assert_eq!(
                accepted.friendly_attributes["mail"],
                ["alice@example.test"],
                "{name}"
            );
            assert_eq!(
                accepted.attributes["urn:mace:dir:attribute-def:eduPersonAffiliation"],
                ["member", "faculty"],
                "{name}"
            );
        }
    }
}

#[test]
fn the_signatures_the_application_requires_must_be_there() {
    let both = load("ssp", "ssp-both");
    let strict = settings_with("ssp", |config| {
        config.security.want_messages_signed = true;
        config.security.want_assertions_signed = true;
    });
    both.check_with(&both.xml, &strict)
        .expect("both are signed");

    let assertion_only = load("ssp", "ssp-assertion");
    refused(
        assertion_only.check_with(&assertion_only.xml, &strict),
        &["no_signed_message"],
    );

    // The Response is signed; the assertion inside the encryption isn't.
    let encrypted = load("ssp", "ssp-encrypted");
    let assertions = settings_with("ssp", |config| {
        config.security.want_assertions_signed = true
    });
    refused(
        encrypted.check_with(&encrypted.xml, &assertions),
        &["no_signed_assertion"],
    );

    let encryption = settings_with("ssp", |config| {
        config.security.want_assertions_encrypted = true
    });
    refused(
        both.check_with(&both.xml, &encryption),
        &["no_encrypted_assertion"],
    );
    encrypted
        .check_with(&encrypted.xml, &encryption)
        .expect("encrypted");

    let name_id = settings_with("ssp", |config| {
        config.security.want_name_id_encrypted = true
    });
    refused(
        both.check_with(&both.xml, &name_id),
        &["no_encrypted_nameid"],
    );
    let cbc = load("ssp", "ssp-cbc");
    cbc.check_with(&cbc.xml, &name_id)
        .expect("ssp-cbc encrypts its NameID");
}

#[test]
fn unsigned_responses_are_refused() {
    let unsigned = load("ssp", "ssp-unsigned");
    refused(unsigned.check(&unsigned.xml), &["no_signature"]);

    // Every signature taken out of a signed response.
    let both = load("ssp", "ssp-both");
    let stripped = remove(
        &both.xml,
        signature_in(&both.xml, SAML, "Assertion").expect("signed"),
    );
    refused(
        both.check(&without_root_signature(&stripped)),
        &["no_signature"],
    );
}

#[test]
fn sha1_is_refused_unless_allowed() {
    let sha1 = load("ssp", "ssp-sha1");
    refused(sha1.check(&sha1.xml), &["sha1_refused"]);
    sha1.check_with(
        &sha1.xml,
        &settings_with("ssp", |config| config.security.allow_sha1 = true),
    )
    .expect("allowed");
}

// --- Changed values ---------------------------------------------------------------------------

#[test]
fn a_changed_value_breaks_the_signature() {
    for (dir, name) in [
        ("ssp", "ssp-both"),
        ("ssp", "ssp-assertion"),
        ("pysaml", "fx-py-both"),
    ] {
        let fixture = load(dir, name);
        let xml = &fixture.xml;
        let name_id = text_of(xml, |node| is(node, SAML, "NameID"));
        refused(
            fixture.check(&replace(xml, name_id, "admin")),
            &["invalid_signature"],
        );

        let value = text_of(xml, |node| is(node, SAML, "AttributeValue"));
        refused(
            fixture.check(&replace(xml, value, "admins")),
            &["invalid_signature"],
        );

        let audience = text_of(xml, |node| is(node, SAML, "Audience"));
        refused(
            fixture.check(&replace(xml, audience, "http://evil.example")),
            &["invalid_signature"],
        );

        let not_on_or_after = find(xml, |node| is(node, SAML, "Conditions")).expect("conditions");
        let conditions = &xml[not_on_or_after.clone()];
        let later = conditions.replacen(
            "NotOnOrAfter=\"2026-12-07T04:",
            "NotOnOrAfter=\"2026-12-07T23:",
            1,
        );
        assert_ne!(conditions, later);
        refused(
            fixture.check(&replace(xml, not_on_or_after, &later)),
            &["invalid_signature"],
        );

        // A new attribute.
        let statement = find(xml, |node| is(node, SAML, "AttributeStatement")).expect("attributes");
        let prefix = &xml[statement.start + 1
            ..statement.start + xml[statement.start..].find(':').expect("prefixed")];
        let added = format!(
            "<{prefix}:Attribute Name=\"role\"><{prefix}:AttributeValue>admin</{prefix}:AttributeValue></{prefix}:Attribute>"
        );
        refused(
            fixture.check(&insert(xml, after_start_tag(xml, &statement), &added)),
            &["invalid_signature"],
        );

        // A changed signature value.
        let value = text_of(xml, |node| node.tag_name().name() == "SignatureValue");
        let changed = flip(&xml[value.clone()]);
        refused(
            fixture.check(&replace(xml, value, &changed)),
            &["invalid_signature"],
        );
    }
}

#[test]
fn the_unsigned_parts_of_a_response_are_still_checked() {
    // ssp-assertion signs only the assertion: the Response's Destination and InResponseTo aren't
    // covered by a signature, and are checked anyway.
    let fixture = load("ssp", "ssp-assertion");
    let destination = format!("Destination=\"{APP}/saml2/ssp-assertion/acs\"");
    refused(
        fixture.check(&swap(
            &fixture.xml,
            &destination,
            "Destination=\"https://evil.example/acs\"",
        )),
        &["wrong_destination"],
    );

    let request = fixture.request.clone().expect("answers a request");
    let other = swap(
        &fixture.xml,
        &format!("InResponseTo=\"{request}\""),
        "InResponseTo=\"_other\"",
    );
    refused(fixture.check(&other), &["wrong_in_response_to"]);

    let issuer = response_issuer(&fixture.xml);
    let text = issuer.start + fixture.xml[issuer.clone()].find('>').expect("tag") + 1;
    let end = before_end_tag(&fixture.xml, &issuer);
    refused(
        fixture.check(&replace(
            &fixture.xml,
            text..end,
            "https://evil.example/idp",
        )),
        &["wrong_issuer"],
    );

    let status = swap(
        &fixture.xml,
        "urn:oasis:names:tc:SAML:2.0:status:Success",
        "urn:oasis:names:tc:SAML:2.0:status:Requester",
    );
    refused(fixture.check(&status), &["status"]);
}

// --- Signatures moved, copied and pointed elsewhere ---------------------------------------------

#[test]
fn signatures_out_of_place_are_refused() {
    let fixture = load("ssp", "ssp-both");
    let xml = &fixture.xml;
    let assertion_signature = signature_in(xml, SAML, "Assertion").expect("signed");
    let signature = xml[assertion_signature.clone()].to_owned();

    // The assertion's signature moved to the Response, next to the Response's own.
    let without = remove(xml, assertion_signature);
    let root = root_signature(&without).expect("signed");
    refused(
        fixture.check(&insert(&without, root.end, &signature)),
        &["wrong_signature"],
    );

    // The Response's signature moved into the assertion, which keeps its own.
    let response_signature = root_signature(xml).expect("signed");
    let moved = xml[response_signature.clone()].to_owned();
    let without = remove(xml, response_signature);
    let at = after_start_tag(&without, &assertion(&without));
    refused(
        fixture.check(&insert(&without, at, &moved)),
        &["wrong_signature"],
    );

    // A signature inside Extensions, or inside the Subject.
    let prefix = root_prefix(xml);
    let extensions = format!("<{prefix}:Extensions>{signature}</{prefix}:Extensions>");
    refused(
        fixture.check(&insert(xml, response_issuer(xml).end, &extensions)),
        &["wrong_signature"],
    );
    let subject = find(xml, |node| is(node, SAML, "Subject")).expect("a subject");
    refused(
        fixture.check(&insert(xml, after_start_tag(xml, &subject), &signature)),
        &["wrong_signature"],
    );

    // A signature whose reference points at another element than its parent.
    let assertion_only = load("ssp", "ssp-assertion");
    let response_id = id_of(&assertion_only.xml, is_root);
    let assertion_id = id_of(&assertion_only.xml, |node| is(node, SAML, "Assertion"));
    let reference = format!("URI=\"#{assertion_id}\"");
    let pointed = swap(
        &assertion_only.xml,
        &reference,
        &format!("URI=\"#{response_id}\""),
    );
    refused(assertion_only.check(&pointed), &["wrong_signature"]);

    // An empty URI in the assertion's signature would sign the whole document.
    refused(
        assertion_only.check(&swap(&assertion_only.xml, &reference, "URI=\"\"")),
        &["wrong_signature"],
    );

    // A reference by XPointer.
    let xpointer = swap(
        &assertion_only.xml,
        &reference,
        &format!("URI=\"#xpointer(id('{assertion_id}'))\""),
    );
    refused(assertion_only.check(&xpointer), &["wrong_signature"]);
}

#[test]
fn the_structure_of_a_signature_is_checked() {
    let fixture = load("ssp", "ssp-assertion");
    let xml = &fixture.xml;
    let exclusive = "<ds:Transform Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"/>";
    let enveloped =
        "<ds:Transform Algorithm=\"http://www.w3.org/2000/09/xmldsig#enveloped-signature\"/>";

    // An XPath transform instead of canonicalization.
    let xpath = "<ds:Transform Algorithm=\"http://www.w3.org/TR/1999/REC-xpath-19991116\"><ds:XPath>1</ds:XPath></ds:Transform>";
    refused(
        fixture.check(&swap(xml, exclusive, xpath)),
        &["unsupported_algorithm"],
    );

    // XSLT.
    let xslt = "<ds:Transform Algorithm=\"http://www.w3.org/TR/1999/REC-xslt-19991116\"/>";
    refused(
        fixture.check(&swap(xml, exclusive, xslt)),
        &["unsupported_algorithm"],
    );

    // No enveloped-signature transform: the signature would cover itself.
    refused(
        fixture.check(&swap(xml, enveloped, "")),
        &["wrong_signature", "unsupported_algorithm"],
    );

    // Canonicalization with comments.
    let with_comments =
        "<ds:Transform Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#WithComments\"/>";
    let changed = swap(xml, exclusive, with_comments);
    refused(
        fixture.check(&changed),
        &["invalid_signature", "unsupported_algorithm"],
    );

    // A second Reference.
    let reference = find(xml, |node| is(node, DS, "Reference")).expect("a reference");
    refused(
        fixture.check(&insert(xml, reference.end, &xml[reference.clone()])),
        &["wrong_signature"],
    );

    // An Object inside the signature.
    let signature = signature_in(xml, SAML, "Assertion").expect("signed");
    let object = insert(
        xml,
        before_end_tag(xml, &signature),
        "<ds:Object><x/></ds:Object>",
    );
    refused(fixture.check(&object), &["wrong_signature"]);

    // An HMAC signature method, which would be keyed with something an attacker knows.
    let hmac = swap(
        xml,
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256",
        "http://www.w3.org/2000/09/xmldsig#hmac-sha1",
    );
    refused(
        fixture.check(&hmac),
        &["unsupported_algorithm", "sha1_refused"],
    );
    let hmac = swap(
        xml,
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256",
        "http://www.w3.org/2001/04/xmldsig-more#hmac-sha256",
    );
    refused(fixture.check(&hmac), &["unsupported_algorithm"]);

    // A digest that is too short to be one.
    let digest = text_of(xml, |node| node.tag_name().name() == "DigestValue");
    refused(
        fixture.check(&replace(xml, digest, "AAAA")),
        &["wrong_signature"],
    );
}

// --- Signature wrapping: SAML Raider's XSW1 to XSW8, and variants ------------------------------

/// Every way an evil copy can sit next to the signed original.
fn wrapped(fixture: &Fixture) -> Vec<(&'static str, String)> {
    let xml = &fixture.xml;
    let mut attacks = Vec::new();
    let assertion_range = assertion(xml);
    let original_assertion = &xml[assertion_range.clone()];
    let assertion_id = id_of(xml, |node| is(node, SAML, "Assertion"));
    let response_id = id_of(xml, is_root);
    let unsigned = unsigned_assertion(xml);
    let name_id = &xml[text_of(xml, |node| is(node, SAML, "NameID"))];
    let evil_unsigned = evil(&unsigned, name_id, &assertion_id, "_evil");
    let evil_signed = evil(original_assertion, name_id, &assertion_id, &assertion_id);
    let prefix = root_prefix(xml);

    // XSW1 and XSW2: an evil Response with a new ID, holding the signature of the original, with
    // an unsigned copy of the original inside the signature (XSW1) or before it (XSW2).
    if let Some(response_signature) = root_signature(xml) {
        let copy = remove(xml, response_signature);
        let copy = &copy[parse(&copy).root_element().range()];
        let evil_response = swap(
            &replace(xml, assertion_range.clone(), &evil_signed),
            &format!("ID=\"{response_id}\""),
            "ID=\"_evil_response\"",
        );
        let signature = root_signature(&evil_response).expect("still signed");
        attacks.push((
            "XSW1",
            insert(
                &evil_response,
                before_end_tag(&evil_response, &signature),
                copy,
            ),
        ));
        attacks.push(("XSW2", insert(&evil_response, signature.start, copy)));
    }

    // XSW3: an evil assertion before the signed one.
    attacks.push(("XSW3", insert(xml, assertion_range.start, &evil_unsigned)));

    // XSW4: the signed assertion inside the evil one.
    let wrapper = insert(
        &evil_unsigned,
        evil_unsigned.rfind("</").expect("closes"),
        original_assertion,
    );
    attacks.push(("XSW4", replace(xml, assertion_range.clone(), &wrapper)));

    // XSW5: the evil assertion keeps the signature and the ID; an unsigned copy of the original
    // goes at the end of the Response.
    let xsw5 = replace(xml, assertion_range.clone(), &evil_signed);
    attacks.push((
        "XSW5",
        insert(&xsw5, xsw5.rfind("</").expect("closes"), &unsigned),
    ));

    // XSW6 and XSW8: the evil assertion keeps the signature, with the original inside the
    // signature (XSW6), or inside an Object of it (XSW8).
    let with_evil = replace(
        xml,
        assertion_range.clone(),
        &evil(original_assertion, name_id, &assertion_id, "_evil"),
    );
    if let Some(signature) = signature_in(&with_evil, SAML, "Assertion") {
        let at = before_end_tag(&with_evil, &signature);
        attacks.push(("XSW6", insert(&with_evil, at, original_assertion)));
        let object = format!("<ds:Object xmlns:ds=\"{DS}\">{original_assertion}</ds:Object>");
        attacks.push(("XSW8", insert(&with_evil, at, &object)));
    }

    // XSW7: the signed original inside Extensions, the evil one as the assertion.
    let xsw7 = replace(xml, assertion_range.clone(), &evil_unsigned);
    let extensions = format!("<{prefix}:Extensions>{original_assertion}</{prefix}:Extensions>");
    attacks.push((
        "XSW7",
        insert(&xsw7, response_issuer(&xsw7).end, &extensions),
    ));

    // The evil assertion takes the original's ID, and holds the original.
    let same_id = evil(&unsigned, name_id, &assertion_id, &assertion_id);
    let nested = insert(
        &same_id,
        same_id.rfind("</").expect("closes"),
        original_assertion,
    );
    attacks.push((
        "same ID, original nested",
        replace(xml, assertion_range.clone(), &nested),
    ));

    // The evil assertion takes the original's ID, and comes first.
    attacks.push((
        "same ID, evil first",
        insert(xml, assertion_range.start, &same_id),
    ));

    // Two copies of the signed assertion.
    attacks.push((
        "assertion twice",
        insert(xml, assertion_range.end, original_assertion),
    ));

    // An evil assertion inside an attribute value of the original, or in an Advice.
    let value = text_of(xml, |node| is(node, SAML, "AttributeValue"));
    attacks.push((
        "assertion in an attribute value",
        replace(xml, value, &evil_unsigned),
    ));
    let conditions = find(xml, |node| is(node, SAML, "Conditions")).expect("conditions");
    let advice = format!("<saml:Advice xmlns:saml=\"{SAML}\">{evil_unsigned}</saml:Advice>");
    attacks.push((
        "assertion in an Advice",
        insert(xml, conditions.end, &advice),
    ));

    // An evil EncryptedAssertion next to the signed assertion.
    let encrypted = __private::encrypt(
        &evil_unsigned,
        &read("keys/sp.crt"),
        EncryptionAlgorithm::Aes128Gcm,
    )
    .expect("encrypts");
    let encrypted = format!(
        "<saml:EncryptedAssertion xmlns:saml=\"{SAML}\">{encrypted}</saml:EncryptedAssertion>"
    );
    attacks.push((
        "an encrypted assertion as well",
        insert(xml, assertion_range.end, &encrypted),
    ));

    attacks
}

#[test]
fn every_signature_wrapping_attack_is_refused() {
    let mut count = 0;
    for (dir, name) in [
        ("ssp", "ssp-both"),
        ("ssp", "ssp-assertion"),
        ("pysaml", "fx-py-both"),
    ] {
        let fixture = load(dir, name);
        let attacks = wrapped(&fixture);
        for (attack, xml) in attacks {
            assert!(
                Document::parse(&xml).is_ok(),
                "{name} {attack}: the attack must be well-formed XML"
            );
            for required in [false, true] {
                let config = settings_with(dir, |config| {
                    config.security.want_assertions_signed = required
                });
                let result = fixture.check_with(&xml, &config);
                let Err((code, reason)) = result else {
                    panic!(
                        "{name} {attack}: accepted as {:?}",
                        result.map(|accepted| accepted.name_id)
                    );
                };
                assert!(
                    [
                        "wrong_number_of_assertions",
                        "duplicate_id",
                        "wrong_signature",
                        "invalid_signature",
                        "no_signed_assertion",
                        "no_signature",
                    ]
                    .contains(&code),
                    "{name} {attack}: refused as `{code}` ({reason})"
                );
                count += 1;
            }
        }
    }
    // 12 attacks on each response, 2 more on the two whose Response is signed, twice each.
    assert_eq!(count, (12 * 3 + 2 * 2) * 2);
}

// --- Values the identity provider signed, but not for this application --------------------------

#[test]
fn wrong_values_signed_by_the_identity_provider_are_refused() {
    for (dir, name) in [("ssp", "ssp-assertion"), ("pysaml", "fx-py-both")] {
        let fixture = load(dir, name);
        let assertion_id = id_of(&fixture.xml, |node| is(node, SAML, "Assertion"));
        // Sign the assertion again; drop the Response's signature, which no longer matches.
        let resigned = |xml: &str| resign(dir, &without_root_signature(xml), &assertion_id);

        // The original, signed again, still passes: the refusals below are about the values.
        fixture
            .check(&resigned(&fixture.xml))
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));

        let audience = text_of(&fixture.xml, |node| is(node, SAML, "Audience"));
        refused(
            fixture.check(&resigned(&replace(
                &fixture.xml,
                audience,
                "http://other.example/sp",
            ))),
            &["wrong_audience"],
        );

        let issuer = text_of(&fixture.xml, |node| {
            is(node, SAML, "Issuer")
                && node
                    .parent_element()
                    .is_some_and(|parent| is(parent, SAML, "Assertion"))
        });
        refused(
            fixture.check(&resigned(&replace(
                &fixture.xml,
                issuer,
                "https://evil.example/idp",
            ))),
            &["wrong_issuer"],
        );

        let recipient = format!("Recipient=\"{APP}/saml2/{name}/acs\"");
        refused(
            fixture.check(&resigned(&swap(
                &fixture.xml,
                &recipient,
                "Recipient=\"https://evil.example/acs\"",
            ))),
            &["wrong_recipient"],
        );
        refused(
            fixture.check(&resigned(&swap(&fixture.xml, &recipient, ""))),
            &["wrong_recipient"],
        );

        let bearer = "urn:oasis:names:tc:SAML:2.0:cm:bearer";
        let holder_of_key = "urn:oasis:names:tc:SAML:2.0:cm:holder-of-key";
        refused(
            fixture.check(&resigned(&swap(&fixture.xml, bearer, holder_of_key))),
            &["wrong_subject_confirmation"],
        );

        let destination = format!("Destination=\"{APP}/saml2/{name}/acs\"");
        refused(
            fixture.check(&resigned(&swap(
                &fixture.xml,
                &destination,
                "Destination=\"https://evil.example/acs\"",
            ))),
            &["wrong_destination"],
        );

        // The assertion answers another request than the Response.
        let request = fixture.request.clone().expect("answers a request");
        let in_response_to = format!("InResponseTo=\"{request}\"");
        let assertion = assertion(&fixture.xml);
        let changed = fixture.xml[assertion.clone()]
            .replace(&in_response_to, "InResponseTo=\"_someone-else\"");
        refused(
            fixture.check(&resigned(&replace(&fixture.xml, assertion, &changed))),
            &["wrong_in_response_to"],
        );

        // Both answer another request.
        refused(
            fixture.check(&resigned(
                &fixture
                    .xml
                    .replace(&in_response_to, "InResponseTo=\"_someone-else\""),
            )),
            &["wrong_in_response_to"],
        );
    }

    // Another audience in a second restriction: every AudienceRestriction must name the
    // application.
    let fixture = load("ssp", "ssp-assertion");
    let assertion_id = id_of(&fixture.xml, |node| is(node, SAML, "Assertion"));
    let restriction =
        find(&fixture.xml, |node| is(node, SAML, "AudienceRestriction")).expect("restricted");
    let extra = "<saml:AudienceRestriction><saml:Audience>http://other.example/sp</saml:Audience></saml:AudienceRestriction>";
    refused(
        fixture.check(&resign(
            "ssp",
            &insert(&fixture.xml, restriction.end, extra),
            &assertion_id,
        )),
        &["wrong_audience"],
    );
}

#[test]
fn a_certificate_or_key_of_someone_else_is_refused() {
    let fixture = load("ssp", "ssp-both");

    // The configured certificate isn't the identity provider's.
    let attacker = settings_with("ssp", |config| {
        config.idp.x509_certs = vec![read("keys/attacker.crt")]
    });
    refused(
        fixture.check_with(&fixture.xml, &attacker),
        &["invalid_signature"],
    );

    // An attacker signs a changed message with their own key, and puts their certificate in
    // KeyInfo.
    let assertion_only = load("ssp", "ssp-assertion");
    let assertion_id = id_of(&assertion_only.xml, |node| is(node, SAML, "Assertion"));
    let name_id = text_of(&assertion_only.xml, |node| is(node, SAML, "NameID"));
    let changed = replace(&assertion_only.xml, name_id, "admin");
    let without = remove(
        &changed,
        signature_in(&changed, SAML, "Assertion").expect("signed"),
    );
    let forged = __private::sign(
        &without,
        &assertion_id,
        &read("keys/attacker.key"),
        Some(&read("keys/attacker.crt")),
        SignatureAlgorithm::RsaSha256,
        DigestAlgorithm::Sha256,
    )
    .expect("signs");
    refused(assertion_only.check(&forged), &["invalid_signature"]);

    // With a fingerprint instead of a certificate: the certificate in KeyInfo must match it.
    let fingerprint = |path: &str| {
        let pem = read(path);
        let body: String = pem
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect();
        let der = base64::engine::general_purpose::STANDARD
            .decode(body)
            .expect("base64");
        sha2::Sha256::digest(&der)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let pinned = |path: &str| {
        let fingerprint = fingerprint(path);
        settings_with("ssp", move |config| {
            config.idp.x509_certs = Vec::new();
            config.idp.cert_fingerprint = Some(fingerprint);
        })
    };
    assertion_only
        .check_with(&assertion_only.xml, &pinned("keys/idp.crt"))
        .expect("the fingerprint matches");
    refused(
        assertion_only.check_with(&forged, &pinned("keys/idp.crt")),
        &["invalid_signature"],
    );
    refused(
        assertion_only.check_with(&assertion_only.xml, &pinned("keys/attacker.crt")),
        &["invalid_signature"],
    );

    // The identity provider's certificate in KeyInfo, with a signature by the attacker's key.
    let idp_certificate = __private::sign(
        &without,
        &assertion_id,
        &read("keys/attacker.key"),
        Some(&read("keys/idp.crt")),
        SignatureAlgorithm::RsaSha256,
        DigestAlgorithm::Sha256,
    )
    .expect("signs");
    refused(
        assertion_only.check(&idp_certificate),
        &["invalid_signature"],
    );
    refused(
        assertion_only.check_with(&idp_certificate, &pinned("keys/idp.crt")),
        &["invalid_signature"],
    );

    // A certificate rollover: the old and the new certificate are both trusted.
    let rollover = settings_with("ssp", |config| {
        config.idp.x509_certs = vec![read("keys/idp-next.crt"), read("keys/idp.crt")]
    });
    fixture
        .check_with(&fixture.xml, &rollover)
        .expect("one of them signed it");
}

// --- Time, requests and replays -----------------------------------------------------------------

fn attribute_time(xml: &str, element: &str, attribute: &str) -> i64 {
    let document = parse(xml);
    let node = document
        .descendants()
        .find(|node| is(*node, SAML, element))
        .expect("the element exists");
    __check::time(node.attribute(attribute).expect("the attribute exists"))
}

#[test]
fn assertions_are_only_valid_in_their_window() {
    for (dir, name) in [("ssp", "ssp-both"), ("pysaml", "fx-py-both")] {
        let fixture = load(dir, name);
        let not_before = attribute_time(&fixture.xml, "Conditions", "NotBefore");
        let not_on_or_after = attribute_time(&fixture.xml, "Conditions", "NotOnOrAfter");
        let config = settings(dir);
        let at = |now: i64| fixture.check_at(&fixture.xml, &config, now);

        // Within the 180 seconds of skew, on both sides.
        at(not_before - 170)
            .unwrap_or_else(|error| panic!("{name} early, within the skew: {error:?}"));
        at(not_on_or_after + 170)
            .unwrap_or_else(|error| panic!("{name} late, within the skew: {error:?}"));
        refused(at(not_before - 190), &["not_yet_valid"]);
        refused(at(not_on_or_after + 190), &["expired"]);
        refused(at(not_on_or_after + 86_400), &["expired"]);

        // No skew: NotOnOrAfter is the first second it isn't valid.
        let strict = settings_with(dir, |config| {
            config.security.allowed_clock_skew = std::time::Duration::ZERO
        });
        refused(
            fixture.check_at(&fixture.xml, &strict, not_on_or_after),
            &["expired"],
        );
        fixture
            .check_at(&fixture.xml, &strict, not_on_or_after - 1)
            .expect("still valid");
        refused(
            fixture.check_at(&fixture.xml, &strict, not_before - 1),
            &["not_yet_valid"],
        );
    }

    // The subject confirmation expires on its own, even when the conditions don't.
    let fixture = load("ssp", "ssp-assertion");
    let assertion_id = id_of(&fixture.xml, |node| is(node, SAML, "Assertion"));
    let data = find(&fixture.xml, |node| {
        is(node, SAML, "SubjectConfirmationData")
    })
    .expect("confirmation data");
    let expires = attribute_time(&fixture.xml, "SubjectConfirmationData", "NotOnOrAfter");
    let early = __private::time(fixture.now - 600);
    let changed = fixture.xml[data.clone()].replacen(&__private::time(expires), &early, 1);
    let message = resign("ssp", &replace(&fixture.xml, data, &changed), &assertion_id);
    refused(fixture.check(&message), &["expired"]);
}

#[test]
fn responses_must_answer_a_request_of_this_browser() {
    let fixture = load("ssp", "ssp-both");
    let config = settings("ssp");
    let request = fixture.request.clone().expect("answers one");

    // No request waiting, another request waiting, the request among others.
    refused(
        __check::response(fixture.idp, &config, APP, &fixture.xml, &[], fixture.now),
        &["wrong_in_response_to"],
    );
    refused(
        __check::response(
            fixture.idp,
            &config,
            APP,
            &fixture.xml,
            &["_other"],
            fixture.now,
        ),
        &["wrong_in_response_to"],
    );
    __check::response(
        fixture.idp,
        &config,
        APP,
        &fixture.xml,
        &["_other", &request],
        fixture.now,
    )
    .expect("one of those waiting");

    // A response for another identity provider of the same application.
    let mut elsewhere = settings("ssp");
    elsewhere.idp.entity_id = "https://idp.example/other".to_owned();
    refused(
        __check::response(
            "ssp-both",
            &elsewhere,
            APP,
            &fixture.xml,
            &[&request],
            fixture.now,
        ),
        &["wrong_issuer"],
    );
    refused(
        __check::response(
            "ssp-assertion",
            &config,
            APP,
            &fixture.xml,
            &[&request],
            fixture.now,
        ),
        &["wrong_destination", "wrong_audience"],
    );

    // A login started at the identity provider answers no request.
    let unsolicited = load("ssp", "ssp-both-unsolicited");
    refused(
        unsolicited.check_with(&unsolicited.xml, &config),
        &["unsolicited"],
    );
    let allowed = settings_with("ssp", |config| {
        config.security.reject_unsolicited_responses = false
    });
    let accepted = unsolicited
        .check_with(&unsolicited.xml, &allowed)
        .expect("allowed");
    assert_eq!(accepted.in_response_to, None);

    // Allowing unsolicited responses doesn't allow answers to requests that aren't waiting.
    refused(
        __check::response(fixture.idp, &allowed, APP, &fixture.xml, &[], fixture.now),
        &["wrong_in_response_to"],
    );
}

// --- Comments, entities and DTDs -------------------------------------------------------------

#[test]
fn comments_in_values_do_not_cut_them_short() {
    for (dir, name) in [
        ("ssp", "ssp-both"),
        ("ssp", "ssp-assertion"),
        ("pysaml", "fx-py-both"),
    ] {
        let fixture = load(dir, name);
        let original = fixture.check(&fixture.xml).expect("valid");
        let range = text_of(&fixture.xml, |node| is(node, SAML, "NameID"));
        let value = &fixture.xml[range.clone()];
        let (head, tail) = value.split_at(value.len() / 2);

        // Signatures don't cover comments, so the response stays valid, and the value must stay
        // whole: `admin@example.test<!---->.evil.example` mustn't be read as `admin@example.test`.
        for inserted in ["<!---->", "<!-- .evil.example -->", "<!--x--><!--y-->"] {
            let commented = replace(
                &fixture.xml,
                range.clone(),
                &format!("{head}{inserted}{tail}"),
            );
            let accepted = fixture
                .check(&commented)
                .unwrap_or_else(|error| panic!("{name}: {error:?}"));
            assert_eq!(accepted.name_id, original.name_id, "{name} {inserted}");
        }
        let at_start = replace(&fixture.xml, range.clone(), &format!("<!---->{value}"));
        assert_eq!(
            fixture.check(&at_start).expect("valid").name_id,
            original.name_id,
            "{name}"
        );

        // CDATA and character references are the same text.
        let cdata = replace(
            &fixture.xml,
            range.clone(),
            &format!("{head}<![CDATA[{tail}]]>"),
        );
        assert_eq!(
            fixture.check(&cdata).expect("valid").name_id,
            original.name_id,
            "{name}"
        );
        let first = value.chars().next().expect("a value");
        let reference = replace(
            &fixture.xml,
            range.clone(),
            &format!("&#{};{}", u32::from(first), &value[first.len_utf8()..]),
        );
        assert_eq!(
            fixture.check(&reference).expect("valid").name_id,
            original.name_id,
            "{name}"
        );

        // A comment in an attribute value.
        let value_range = text_of(&fixture.xml, |node| is(node, SAML, "AttributeValue"));
        let attribute = &fixture.xml[value_range.clone()];
        let (start, end) = attribute.split_at(attribute.len() / 2);
        let commented = replace(&fixture.xml, value_range, &format!("{start}<!---->{end}"));
        assert_eq!(
            fixture.check(&commented).expect("valid").attributes,
            original.attributes,
            "{name}"
        );

        // A processing instruction isn't text either, and an element is refused.
        let instruction = replace(
            &fixture.xml,
            range.clone(),
            &format!("{head}<?evil x?>{tail}"),
        );
        refused(
            fixture.check(&instruction),
            &["invalid_signature", "invalid_xml"],
        );
        let element = replace(&fixture.xml, range, &format!("{head}<b/>{tail}"));
        refused(
            fixture.check(&element),
            &["invalid_signature", "invalid_xml"],
        );
    }
}

#[test]
fn dtds_and_entities_are_refused() {
    let fixture = load("ssp", "ssp-both");
    let document = parse(&fixture.xml);
    let body = &fixture.xml[document.root_element().range()];
    for prolog in [
        "<!DOCTYPE samlp:Response>",
        "<!DOCTYPE samlp:Response [<!ENTITY x \"y\">]>",
        "<!DOCTYPE samlp:Response [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]>",
        "<!DOCTYPE samlp:Response SYSTEM \"http://evil.example/saml.dtd\">",
        "<!DOCTYPE r [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;\"><!ENTITY c \"&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;\">]>",
        "<!DOCTYPE samlp:Response [<!ENTITY % p SYSTEM \"http://evil.example/p.dtd\"> %p;]>",
        "<?xml version=\"1.0\"?>\n<!DOCTYPE samlp:Response [<!ATTLIST samlp:Response ID ID #IMPLIED>]>",
    ] {
        refused(fixture.check(&format!("{prolog}{body}")), &["xml"]);
    }

    // An entity used in a value, declared nowhere.
    let range = text_of(&fixture.xml, |node| is(node, SAML, "NameID"));
    refused(
        fixture.check(&replace(&fixture.xml, range, "&xxe;")),
        &["xml"],
    );

    // A DTD in an encrypted assertion: build one with the application's certificate.
    let assertion_only = load("ssp", "ssp-assertion");
    let assertion = assertion(&assertion_only.xml);
    let plain = &assertion_only.xml[assertion.clone()];
    let encrypted = __private::encrypt(plain, &read("keys/sp.crt"), EncryptionAlgorithm::Aes128Gcm)
        .expect("encrypts");
    let wrapped = format!("<saml:EncryptedAssertion>{encrypted}</saml:EncryptedAssertion>");
    let message = replace(&assertion_only.xml, assertion.clone(), &wrapped);
    assertion_only
        .check(&message)
        .expect("the encrypted assertion passes");
    let hostile = format!("<!DOCTYPE x [<!ENTITY e SYSTEM \"file:///etc/passwd\">]>{plain}");
    let encrypted = __private::encrypt(
        &hostile,
        &read("keys/sp.crt"),
        EncryptionAlgorithm::Aes128Gcm,
    )
    .expect("encrypts");
    let message = replace(
        &assertion_only.xml,
        assertion,
        &format!("<saml:EncryptedAssertion>{encrypted}</saml:EncryptedAssertion>"),
    );
    refused(assertion_only.check(&message), &["decryption_failed"]);
}

// --- Encryption -------------------------------------------------------------------------------

/// The `CipherValue` of the content (not of the key) of the first encrypted element.
fn content_cipher(xml: &str) -> Range<usize> {
    text_of(xml, |node| {
        is(node, XENC, "CipherValue")
            && node
                .parent()
                .and_then(|data| data.parent())
                .is_some_and(|parent| is(parent, XENC, "EncryptedData"))
    })
}

fn key_cipher(xml: &str) -> Range<usize> {
    text_of(xml, |node| {
        is(node, XENC, "CipherValue")
            && node
                .parent()
                .and_then(|data| data.parent())
                .is_some_and(|parent| is(parent, XENC, "EncryptedKey"))
    })
}

#[test]
fn a_signed_ciphertext_is_checked_before_it_is_decrypted() {
    // ssp-encrypted signs the Response, which covers the ciphertext.
    let fixture = load("ssp", "ssp-encrypted");
    let cipher = content_cipher(&fixture.xml);
    let changed = flip(&fixture.xml[cipher.clone()]);
    refused(
        fixture.check(&replace(&fixture.xml, cipher, &changed)),
        &["invalid_signature"],
    );
}

#[test]
fn changed_ciphertexts_all_get_the_same_answer() {
    // Nothing signs these ciphertexts: ssp-cbc signs only the assertion inside, and
    // ssp-encrypted's Response signature is taken out. With CBC an attacker can change the
    // plaintext blindly; any answer but one would tell them something about it.
    let inner = load("ssp", "ssp-cbc");
    let outer = load("ssp", "ssp-encrypted");
    let stripped = without_root_signature(&outer.xml);
    let mut answers = Vec::new();
    for (fixture, xml) in [(&inner, inner.xml.clone()), (&outer, stripped.clone())] {
        let cipher = content_cipher(&xml);
        let text = xml[cipher.clone()].to_owned();
        for changed in [
            flip(&text),
            flip_at(&text, 30),
            flip_at(&text, 60),
            flip_last(&text),
            truncated(&text),
        ] {
            match fixture.check(&replace(&xml, cipher.clone(), &changed)) {
                Ok(accepted) => panic!("accepted as {}", accepted.name_id),
                Err(answer) => answers.push(answer),
            }
        }
        let key = key_cipher(&xml);
        let changed = flip(&xml[key.clone()]);
        answers.push(
            fixture
                .check(&replace(&xml, key, &changed))
                .map(|_| ())
                .expect_err("refused"),
        );
    }
    // The unchanged ciphertext of ssp-encrypted holds an unsigned assertion: the same answer.
    answers.push(outer.check(&stripped).map(|_| ()).expect_err("unsigned"));
    let first = answers[0].clone();
    assert_eq!(first.0, "decryption_failed");
    for answer in &answers {
        assert_eq!(answer, &first);
    }

    // AES-GCM's tag catches any change; pysaml2 signs the Response, so take that out first.
    for name in ["fx-py-gcm", "fx-py-3des"] {
        let fixture = load("pysaml", name);
        let xml = without_root_signature(&fixture.xml);
        let cipher = content_cipher(&xml);
        let changed = flip(&xml[cipher.clone()]);
        let answer = fixture
            .check(&replace(&xml, cipher, &changed))
            .map(|_| ())
            .expect_err("refused");
        assert_eq!(answer, first, "{name}");
    }
}

#[test]
fn encrypted_assertions_need_the_right_key_and_algorithms() {
    let inner = load("ssp", "ssp-cbc");

    // Another key of the application.
    let other_key = settings_with("ssp", |config| {
        config.sp.private_key = Some(read("keys/sp-next.key"));
        config.sp.x509_cert = Some(read("keys/sp-next.crt"));
    });
    refused(
        inner.check_with(&inner.xml, &other_key),
        &["decryption_failed"],
    );

    // No key at all.
    let no_key = settings_with("ssp", |config| {
        config.sp.private_key = None;
        config.sp.x509_cert = None;
    });
    refused(
        inner.check_with(&inner.xml, &no_key),
        &["decryption_failed"],
    );

    // RSA PKCS #1 v1.5 key transport is refused before anything is decrypted.
    let rsa15 = swap(
        &inner.xml,
        "http://www.w3.org/2001/04/xmlenc#rsa-oaep-mgf1p",
        "http://www.w3.org/2001/04/xmlenc#rsa-1_5",
    );
    refused(inner.check(&rsa15), &["encryption_algorithm_not_allowed"]);

    // CBC and Triple DES can be turned off; GCM stays.
    let no_cbc = settings_with("ssp", |config| config.security.allow_cbc = false);
    refused(
        inner.check_with(&inner.xml, &no_cbc),
        &["encryption_algorithm_not_allowed"],
    );
    let py_no_cbc = settings_with("pysaml", |config| config.security.allow_cbc = false);
    let triple_des = load("pysaml", "fx-py-3des");
    refused(
        triple_des.check_with(&triple_des.xml, &py_no_cbc),
        &["encryption_algorithm_not_allowed"],
    );
    let gcm = load("pysaml", "fx-py-gcm");
    gcm.check_with(&gcm.xml, &py_no_cbc)
        .expect("GCM stays allowed");

    // An algorithm nobody should use.
    let unknown = swap(
        &gcm.xml,
        "http://www.w3.org/2009/xmlenc11#aes256-gcm",
        "http://www.w3.org/2001/04/xmlenc#kw-aes256",
    );
    refused(
        gcm.check(&without_root_signature(&unknown)),
        &["encryption_algorithm_not_allowed"],
    );
}

// --- Logout messages --------------------------------------------------------------------------

#[test]
fn logout_requests_from_the_identity_provider_are_checked() {
    for (dir, idp, file) in [
        ("ssp", "ssp-both", "ssp-both-logout-request"),
        ("pysaml", "fx-py-both", "fx-py-both-logout-request"),
    ] {
        let manifest = manifest(dir);
        let now = __check::time(manifest[file]["issue_instant"].as_str().expect("time")) + 5;
        let query = read(&format!("{dir}/{file}.query"));
        let xml = read(&format!("{dir}/{file}.xml"));
        let config = settings(dir);
        let signed = settings_with(dir, |config| config.security.want_messages_signed = true);
        let check = |query: &str, config: &IdpConfig| {
            __check::logout_request(idp, config, APP, Some(query), None, now)
        };
        let code = |query: &str, config: &IdpConfig| check(query, config).expect_err("refused").0;

        let (name_id, session_indexes) =
            check(&query, &config).unwrap_or_else(|error| panic!("{idp}: {error:?}"));
        assert!(!name_id.is_empty() && xml.contains(&name_id), "{idp}");
        check(&query, &signed).expect("signed");
        if dir == "ssp" {
            assert_eq!(session_indexes.len(), 1);
        }

        // Without the signature.
        let unsigned: String = query
            .split('&')
            .filter(|field| !field.starts_with("Signature=") && !field.starts_with("SigAlg="))
            .collect::<Vec<_>>()
            .join("&");
        check(&unsigned, &config).expect("unsigned is accepted when signatures aren't required");
        assert_eq!(code(&unsigned, &signed), "no_signed_message");

        // A changed RelayState, another message with the same signature, a SigAlg without
        // Signature.
        assert_eq!(
            code(&swap(&query, "RelayState=", "RelayState=evil"), &config),
            "invalid_signature"
        );
        let other = swap(&xml, &format!(">{name_id}<"), ">admin<");
        let resent = __private::redirect_url(
            "http://x/sls",
            false,
            &other,
            None,
            None,
            SignatureAlgorithm::RsaSha256,
        )
        .expect("encodes");
        let message = resent
            .split_once('?')
            .expect("query")
            .1
            .split('&')
            .next()
            .expect("message")
            .to_owned();
        let rest: Vec<&str> = query.split('&').skip(1).collect();
        assert_eq!(
            code(&format!("{message}&{}", rest.join("&")), &config),
            "invalid_signature"
        );
        let half: String = query
            .split('&')
            .filter(|field| !field.starts_with("Signature="))
            .collect::<Vec<_>>()
            .join("&");
        assert_eq!(code(&half, &config), "invalid_binding");

        // Signed with the identity provider's key, but for another issuer, another destination,
        // or expired.
        let (key, _) = idp_key(dir);
        let sign = |xml: &str, algorithm| {
            let url = __private::redirect_url(
                "http://x/sls",
                false,
                xml,
                Some("/"),
                Some(&key),
                algorithm,
            )
            .expect("signs");
            url.split_once('?').expect("query").1.to_owned()
        };
        check(&sign(&xml, SignatureAlgorithm::RsaSha256), &signed).expect("signed again");
        let entity = if dir == "ssp" { SSP_ENTITY } else { PY_ENTITY };
        let issuer = swap(&xml, &format!(">{entity}<"), ">https://evil.example/idp<");
        assert_eq!(
            code(&sign(&issuer, SignatureAlgorithm::RsaSha256), &config),
            "wrong_issuer"
        );
        let elsewhere = swap(
            &xml,
            &format!("{APP}/saml2/{idp}/sls"),
            "https://evil.example/sls",
        );
        assert_eq!(
            code(&sign(&elsewhere, SignatureAlgorithm::RsaSha256), &config),
            "wrong_destination"
        );
        let stale = format!(" NotOnOrAfter=\"{}\"", __private::time(now - 600));
        let expired = match parse(&xml).root_element().attribute("NotOnOrAfter") {
            Some(time) => swap(&xml, &format!(" NotOnOrAfter=\"{time}\""), &stale),
            None => swap(&xml, " ID=\"", &format!("{stale} ID=\"")),
        };
        assert_eq!(
            code(&sign(&expired, SignatureAlgorithm::RsaSha256), &config),
            "expired"
        );

        // SHA-1 in the query string, and signed by another key.
        assert_eq!(
            code(&sign(&xml, SignatureAlgorithm::RsaSha1), &config),
            "sha1_refused"
        );
        let attacker = __private::redirect_url(
            "http://x/sls",
            false,
            &xml,
            None,
            Some(&read("keys/attacker.key")),
            SignatureAlgorithm::RsaSha256,
        )
        .expect("signs");
        assert_eq!(
            code(attacker.split_once('?').expect("query").1, &config),
            "invalid_signature"
        );

        // Two SAMLRequest parameters.
        let first = query.split('&').next().expect("message");
        assert_eq!(
            code(&format!("{first}&{query}"), &config),
            "invalid_binding"
        );

        // A DTD.
        let doctype = format!(
            "<!DOCTYPE x [<!ENTITY e \"e\">]>{}",
            &xml[parse(&xml).root_element().range()]
        );
        let url = __private::redirect_url(
            "http://x/sls",
            false,
            &doctype,
            None,
            Some(&key),
            SignatureAlgorithm::RsaSha256,
        )
        .expect("encodes");
        assert_eq!(code(url.split_once('?').expect("query").1, &config), "xml");
    }
}

#[test]
fn encrypted_name_ids_in_logout_requests_need_a_signature_with_cbc() {
    let manifest = manifest("ssp");
    let now = __check::time(
        manifest["ssp-both-logout-request"]["issue_instant"]
            .as_str()
            .expect("time"),
    ) + 5;
    let xml = read("ssp/ssp-both-logout-request.xml");
    let config = settings("ssp");
    let (key, _) = idp_key("ssp");
    let check = |xml: &str, signed: bool| {
        let url = __private::redirect_url(
            "http://x/sls",
            false,
            xml,
            None,
            signed.then_some(key.as_str()),
            SignatureAlgorithm::RsaSha256,
        )
        .expect("encodes");
        __check::logout_request(
            "ssp-both",
            &config,
            APP,
            Some(url.split_once('?').expect("query").1),
            None,
            now,
        )
    };
    let (name_id, _) = check(&xml, false).expect("valid");

    let element = find(&xml, |node| is(node, SAML, "NameID")).expect("a NameID");
    for (algorithm, unsigned_passes) in [
        (EncryptionAlgorithm::Aes128Cbc, false),
        (EncryptionAlgorithm::Aes256Gcm, true),
    ] {
        let encrypted = __private::encrypt(&xml[element.clone()], &read("keys/sp.crt"), algorithm)
            .expect("encrypts");
        let message = replace(
            &xml,
            element.clone(),
            &format!("<saml:EncryptedID>{encrypted}</saml:EncryptedID>"),
        );
        assert_eq!(
            check(&message, true).expect("signed").0,
            name_id,
            "{algorithm:?}"
        );
        let unsigned = check(&message, false);
        if unsigned_passes {
            assert_eq!(unsigned.expect("GCM").0, name_id);
        } else {
            assert_eq!(
                unsigned.expect_err("CBC unsigned").0,
                "encryption_algorithm_not_allowed"
            );
        }
    }
}

#[test]
fn logout_responses_must_answer_this_browsers_logout() {
    let manifest = manifest("ssp");
    let request = manifest["ssp-assertion-logout-response"]["request_id"]
        .as_str()
        .expect("answers one");
    let query = read("ssp/ssp-assertion-logout-response.query");
    let xml = read("ssp/ssp-assertion-logout-response.xml");
    let config = settings("ssp");
    let check = |query: &str, expected: Option<&str>| {
        __check::logout_response("ssp-assertion", &config, APP, Some(query), None, expected)
    };

    assert_eq!(
        check(&query, Some(request)).expect("valid"),
        "urn:oasis:names:tc:SAML:2.0:status:Success"
    );
    assert_eq!(
        check(&query, Some("_other")).expect_err("another").0,
        "wrong_in_response_to"
    );
    assert_eq!(
        check(&query, None).expect_err("none waiting").0,
        "wrong_in_response_to"
    );
    assert_eq!(
        check(&swap(&query, "RelayState=", "RelayState=x"), Some(request))
            .expect_err("changed")
            .0,
        "invalid_signature"
    );

    // Posted with an XML signature by someone else.
    let id = parse(&xml)
        .root_element()
        .attribute("ID")
        .expect("an ID")
        .to_owned();
    let forged = __private::sign(
        &xml,
        &id,
        &read("keys/attacker.key"),
        None,
        SignatureAlgorithm::RsaSha256,
        DigestAlgorithm::Sha256,
    )
    .expect("signs");
    let posted = __check::logout_response(
        "ssp-assertion",
        &config,
        APP,
        None,
        Some(&forged),
        Some(request),
    );
    assert_eq!(posted.expect_err("forged").0, "invalid_signature");
    let (key, certificate) = idp_key("ssp");
    let genuine = __private::sign(
        &xml,
        &id,
        &key,
        Some(&certificate),
        SignatureAlgorithm::RsaSha256,
        DigestAlgorithm::Sha256,
    )
    .expect("signs");
    __check::logout_response(
        "ssp-assertion",
        &config,
        APP,
        None,
        Some(&genuine),
        Some(request),
    )
    .expect("posted and signed");
}

// --- Helpers -----------------------------------------------------------------------------------

/// Change one base64 character at `percent` of the way through, keeping the length.
fn flip_at(text: &str, percent: usize) -> String {
    let mut bytes: Vec<u8> = text.bytes().collect();
    let start = bytes.len() * percent / 100;
    let at = (start..bytes.len())
        .find(|index| bytes[*index].is_ascii_alphanumeric())
        .expect("base64");
    bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
    String::from_utf8(bytes).expect("ASCII")
}

fn flip(text: &str) -> String {
    flip_at(text, 50)
}

/// Change the last block, where CBC's padding is.
fn flip_last(text: &str) -> String {
    let trimmed = text.trim_end_matches('=');
    let mut bytes: Vec<u8> = trimmed.bytes().collect();
    let at = bytes.len() - 3;
    bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
    let mut changed = String::from_utf8(bytes).expect("ASCII");
    changed.push_str(&text[trimmed.len()..]);
    changed
}

/// One block shorter.
fn truncated(text: &str) -> String {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .expect("base64");
    base64::engine::general_purpose::STANDARD.encode(&decoded[..decoded.len() - 16])
}
